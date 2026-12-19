# Git in a workspace tab

**Goal** — Open Git beside a running terminal or agent and do a full day's repository work there.
Use Fork as the workflow reference and Witty's own tab bar, menus, palette, keyboard conventions and
theme for the interface. Build for Linux first. The design choices below are recommendations for review.

**First demonstration** — Run two agents in linked worktrees. Open Git from the first agent, review
its uncommitted diff against the index, inspect the last commit and jump back to that agent. Switch
to the second worktree from the Git sidebar. See its own changes without changing either shell's
directory or checking out a branch. Ship this read-only workflow first, at the checkpoint in step 3.

**Daily use** — Through step 7, take one of those changes from a selected line to a signed commit,
integrate upstream, resolve a conflict and push. Steps 8–10 cover history repair, repository tools
and integrations. Run step 11 against the whole feature before calling it a Fork replacement.

## What opens

- Add **Open Git** to the New button's dropdown, File menu, command palette, terminal context menu
  and Overview worktree menu. Make the branch label a shortcut with the same accessible action.
  Keep **+** and New Tab for terminals. Open Git always targets the chosen workspace, even when
  `new_terminal = "window"` or automatic repo placement is on.
- Use the invoking terminal's worktree, including the focused pane in a split. If the target is
  ambiguous or outside Git, show the workspace's worktrees with full paths, recent repositories
  and **Open Folder**. Include **Clone** and **Init** when implemented. Never guess from the
  workspace name. Accept local folders only. A shell reporting a remote path cannot select a local
  repository on the user's behalf.
- Insert after the active tab. Focus the existing Git tab for that worktree in this workspace on
  repeated opens. Allow **Open in Another Tab** for independent comparisons. One click in the sidebar's
  **Worktrees** list switches the current tab. Double-click or choose **Open in Next Tab** to keep the
  original view and insert a new neighbor. Changing directories, switching branches or exiting the
  source terminal never retargets a tab. Label it **Git · worktree · branch** with the repo tint,
  enough parent path to distinguish duplicates and a full-path tooltip.
- **Go to Terminal** focuses the source if it still belongs to this worktree, otherwise offers
  matching terminals and **New Terminal Here**. List terminals by tab title, then pane and status.
  Keep the scratch terminal available. Pane splits and terminal commands require a terminal target.

### Three destinations in the same tab

```text
[agent · api] [Git · harbor-api · feature/api] [agent · docs]   + ▾
┌─────────────────┬─────────────────────────────────────────────────────────┐
│ Working Copy  3 │ harbor-api               Fetch   Pull   Push   Tools    │
│ History         │ feature/api   origin/feature/api    1 ahead   0 behind  │
│ Terminals       │ History · All refs                    branch filter ▾   │
│ Worktrees       │ ●─╮  Merge parser fixes      main       Lin    10:42    │
│ Branches        │ │ ●  Keep empty records      api        Pat    09:15    │
│ Remotes         │ ●─╯  Add parser tests                   Lin    08:52    │
│ Tags            │ Commit     Changes     File Tree                        │
│ Stashes         │ M  src/read.rs   │ 41  - if line.is_empty() {           │
│ Submodules      │ A  tests/read.rs │ 41  + if line.is_blank() {           │
└─────────────────┴─────────────────────────────────────────────────────────┘
```

```text
┌─────────────────┬─────────────────────────────────────────────────────────┐
│ Working Copy  3 │ harbor-api               Fetch   Pull   Push   Tools    │
│ History         │ feature/api   origin/feature/api    1 ahead   0 behind  │
│ Terminals       │ Unstaged        │ src/read.rs · Index → Working tree    │
│ Worktrees       │  M src/read.rs  │ @@ read_record @@         Stage hunk  │
│ Branches        │  ? tests/read.rs│ 41 - if line.is_empty() {             │
│ Remotes         │ Staged          │ 41 + if line.is_blank() {             │
│ Tags            │  M src/read.rs  │        Stage lines    Discard lines   │
│ Stashes         │ Summary…                          Pat ▾    □ Amend      │
│ Submodules      │ Description…                        Stash    Commit (1) │
└─────────────────┴─────────────────────────────────────────────────────────┘
```

**History** puts a virtualized commit graph above resizable details, changed files and diff panes.
Select a ref to filter, double-click a commit to inspect its tree, select two revisions to compare.
Show parents and the chosen diff base for merges. Provide back/forward navigation across graph,
file history and blame. Checkout is an explicit action, separate from browsing.

**Working Copy** replaces the graph with unstaged, staged and conflicted files alongside the diff.
Show the current comparison (index to working tree or HEAD to index), selected lines and their
available actions. Keep the commit summary, body, identity, amend option and staged count together.
Default to Working Copy when dirty and History when clean on first open. Refresh preserves the current
view, selection by identity and scroll anchor. At narrow widths collapse the sidebar and switch
between files and diff. Keep actions reachable by keyboard, with visible focus and text labels for
graph and change states. Show progress, cancellation where safe, errors and recent outcomes in Activity.

## Engineering decisions to settle before coding

| Recommendation | Cost and reason |
| --- | --- |
| Give a tab either terminal panes with a focused leaf or a Git target. Keep one ordered tab list and one active tab per workspace. | The model, views, restore and input routing must change together. A window-local panel would be cheaper but would lose server-managed movement, detach and recovery. |
| Run the installed Git on server workers through a dedicated service. Keep terminal context discovery lightweight. | Inherits Git's configuration, hooks, credentials and signing behavior. Requires capability checks, process supervision and parsers. Revisit a library for a specific query only with evidence that the CLI cannot meet its needs. |
| Keep a tab pinned to a validated worktree. Scope shared refs and write coordination to the common Git directory. | Serializing Witty writes across linked worktrees can delay an unrelated commit during a fetch. It gives shared refs and stashes a consistent order. External writers remain independent. |
| Keep repository data out of full workspace updates. | Adds a paged request protocol. It prevents scrolling through history or opening a large diff from multiplying the cost of terminal updates. |

## First review checkpoint · 2026-12-18

Implementation started at `d5a6a42f2`. See [ADR 0063](../../adr/0063-git-tabs-and-interactive-repository-reads.md)
for tab ownership, trust, deadlines and migration. This checkpoint covers the two-agent demonstration.
Step 3 now includes the review tools below. Repository-changing actions start at step 4.

### Reference actions

Compared the [Fork overview](https://git-fork.com/), [Windows 2.24, 6 November](https://git-fork.com/releasenoteswin)
and [Mac 2.72, 20 November](https://git-fork.com/releasenotes) on 18 December 2026.
Windows calls out vertical-tab closing and side-by-side alignment. Mac calls out filtering branch choices
and copying paths from repository menus. Check both for future parity reviews. Their shortcuts differ,
including Ctrl+Shift+G versus Shift+Command+G for tagging. Use Witty's configurable shortcuts and menu
letters on Linux. Keep per-worktree view preferences separate from shared repository configuration.

| User action to exercise | Step | Acceptance scenario |
| --- | --- | --- |
| Open from a branch, menu, palette or worktree and return to a running agent | 1–3 | Use the first demonstration, then move the tab, restart and open the same folder without a terminal |
| Inspect staged and unstaged changes, a merge and a linked checkout | 2–3 | An edit appears on both sides of the index, the merge names its base and the second checkout keeps its own index |
| Search history, inspect a revision, compare branches, follow a rename and blame a line | 3 | Filter a long graph, cross a page boundary, follow a rename through a merge and navigate back |
| Switch between unified and split views, copy a patch and open a file at a line | 3 | Verify alignment and editor line numbers on additions, deletions and mixed line endings |
| Stage, unstage, discard, amend, sign and commit | 4 | Use a hunk context menu and keyboard selection. Edit the file externally before confirmation and verify only reviewed lines can change |
| Manage branches, tags, worktrees and stashes | 5 | Use toolbar, context menu and keyboard paths. Handle identical folder names, a checked-out branch and a locked worktree |
| Merge, rebase, cherry-pick, revert and resolve conflicts | 6 | Interrupt and continue, abort a second operation and retain a conflicting stash |
| Clone, fetch, pull, publish, push and edit remotes | 7 | Filter many branch choices, use a local bare remote and reject a stale lease and failed authentication |
| Reorder, squash, split, reset, bisect and recover | 8 | Recover a tip from the reflog and compare the recovered tree after a rewrite |
| Group repositories, edit settings, run actions, review submodules and use LFS | 9 | Find an existing repo, copy its path, follow a submodule to its parent, exercise absent helpers and compare two worktrees' settings |
| Work with accounts, issues, requests, notifications and agent suggestions | 10 | Simulate two hosts and a revoked session. Check explicit review of any content sent to an agent |
| Check shortcuts, context menus, accessibility, interruption and recovery across all rows | 11 | Run the first demonstration, then the daily-use scenario in a fresh workspace |

### Rulings and open costs

- Keep the real Git tab, migration and both protocol peers in one buildable change. This touches many
  fixtures but eliminates the invalid combination of a Git view and a keyboard target in a hidden shell.
  A window-local experiment would be appropriate only if movement, recovery and detach were unnecessary.
- The demonstration prompted per tab. The daily workflows below now share verified approvals. Older executables without the
  required global options cannot read the repository. The CLI shares Git's own worktree and config
  semantics. An alternative reader must demonstrate equivalent behavior and a measurable benefit.
- Refresh the visible, focused tab every five seconds, on demand and when focus returns. This avoids
  recursive watches and missed filesystem events, but repeats history reads even in an idle checkout.
  The daily workflows below add event coalescing and explicit terminal context notification.
- Cap the first graph page and each preview, and mark partial results. The viewer virtualizes visible
  rows and builds its bounded line and lane indexes when a reply arrives. Revisit that work before
  adding pages, split diff or syntax coloring. Large or long-running queries can hit a limit.
- Rebased on `b9ea66313`, which used protocol version 35 for returning terminals. Version 36 carries
  both changes. A tab that disappears and returns between workspace updates can miss a cancellation.
  A fifteen-second client timeout makes the read retryable and drops late replies.
- The first picker offers local workspace checkouts and typed absolute paths. Recent repositories,
  cloning and initialization belong with the later repository manager and remote operations. A tab
  matches by folder spelling after removing trailing slashes. Aliases through symlinks can open separate
  tabs, each validated by canonical identity.

### Verification of this checkpoint

- After integrating `b9ea66313`, `scripts/check.sh` recorded 7,873 Rust tests passed, 0 failed and
  53 ignored, plus 387 script tests passed and 0 failed. Formatting, Clippy, documentation and
  dependency checks passed.
- The reader built independently and passed all 14 tests. A separate disposable SHA-256 repository
  had 2,048 commits and 2,501 changed paths. All 128 displayed IDs matched Git's topological order.
  The last displayed patch opened, both limits were reported and HEAD and the index stayed unchanged.
- [The socket test](../../../crates/witty-server/tests/git.rs) used scripted agent terminals and real
  linked Git worktrees. It read the first checkout's unstaged patch and commit, sent input back to that
  agent, read the second checkout's staged patch and refreshed after an external edit. Both terminal
  contexts kept their original directories.
- [Window tests](../../../crates/witty-ui/src/app/git/tests.rs) exercised selection, refresh and return
  to the agent. Offscreen renders with sample data covered Changes, History, a narrow window and the
  trust prompt.
- On an isolated Xvfb display with Openbox and software rendering, the debug client and server opened
  Git from the branch and File menu. A real repository showed different staged and unstaged patches
  for one file, an untracked file, a merge and a filtered graph. Returning to the terminal accepted
  keystrokes there. Reopening Git kept the selected commit. A linked checkout refreshed after an external
  edit. Both indexes and HEADs stayed unchanged. Full release checks remain for step 11.

### Sidebar follow-up · 2026-12-18

- The three destinations lead the full-height sidebar. Repository actions and status belong to the
  right panel. Worktrees come first among the lists. The compact popup uses
  the same navigation. Split terminals keep the tab label and show pane numbers separately.
- A single click waits through the double-click interval to avoid replacing the original view
  before a second click. The prompt offers a way back. The daily workflows below add shared approval.
- The sidebar reads branch, remote, tag and stash names separately from the first history page.
  Selecting a tip opens its exact commit. Submodule navigation uses the indexed paths.
- Window tests cover the row order, slot reuse, rename, click cancellation and compact menu.
  A desktop run switched between real linked checkouts, opened neighbors by both gestures and
  selected a branch in History. Both indexes and HEADs stayed unchanged. Before rebase,
  `scripts/check.sh` passed 7,931 Rust tests with 0 failures and 53 ignored, plus 387 script
  tests with 0 failures.

### Git UI guidelines

- Keep Working Copy, History and Terminals above the filter. Start the resizable sidebar at
  280 points. Keep branch status and transport controls in the right panel. Move navigation
  into More when the sidebar would crowd out the preview.
- Use a four-point spacing grid and 8–12 points of outer padding. Allow 36 points for navigation,
  28 for section headers, 24 for sidebar items, 22 for files and 26 for graph rows, including
  gaps. Keep icons inside 16-point boxes and indent children by 18 points. Clip long labels
  to a single line and show the full text on hover.
- Use 14-point headings, 13-point labels and 12-point secondary text. Use the theme's stronger
  text for primary information. Reserve monospace for IDs, statuses and source. Pair color
  with a checkmark for the current branch, an accent edge for selection, a focus outline for
  keyboard navigation and letters for file status.
- Use thin pane borders, distinct header backgrounds and a six-point grab radius on splitters.
  Keep the graph still when changing detail tabs. Keep Stash and Commit beside the editor.
- Place target-specific commands in the row menu. Use 28-point targets with 12 points of
  horizontal padding and visible separators between groups. State the direction of merge
  and rebase and distinguish local from remote deletion. Show shortcuts only when bound.
  Keep existing review and confirmation steps for destructive actions.

### Reviewing history and changes

- The server freezes full tips and labels per snapshot. History uses 128-row pages with carried
  lanes. Filtered lists omit edges across missing commits. A live ref change leaves the current
  selection intact until Refresh. Ignoring replacement refs keeps a previously read commit
  stable even if a replacement appears between pages.
- The window can compare chosen commits, either merge parent or a unique merge base, browse
  changed paths and trees, follow file and folder history and trace blame into a parent. The
  previous path comes from Git. Zero-context blob comparisons account for inserted and deleted
  lines. Insertions and replacements use a labeled nearest position.
- Working Copy and History use one viewer. A background job prepares line numbers and split
  alignment. Context and whitespace comparison options request a fresh Git patch. Copy, Find,
  syntax coloring and view changes use the received text. Opening the current text file uses
  the configured editor and the link worker's checks.
- The read budget is deliberate. Long walks, very large changes, source lines and files have
  [visible limits](../../user/workspaces.md#review-limits). Blob and image previews report type
  and size. Exact matches on long histories can use a unique ID. Ambiguous prefixes and rename
  searches can exhaust the scan budget. Review counts, caps and the selector lifetime are
  separate from future write validation.
- Disposable repositories exercise an empty checkout, bare and shallow history, byte-sensitive
  names, a cross-page merge, force-moved tips, both merge parents, rename blame, binary files,
  long lines and the expanded preview. On a 40,000-commit SHA-256 fixture the sampled first,
  second and two deep pages agreed with Git. A desktop run searched a file, compared both
  parents, followed a line through a rename and returned to the merge. An external branch
  appeared only on Refresh. Both linked indexes and HEADs stayed unchanged.

- The workspace gate passed with 8,031 Rust tests and 391 script checks. 53 Rust tests were
  ignored. The guide build, link crawl and 49 site tests passed.

### Daily Git workflows · 2026-12-18

This checkpoint covers the remaining status notifications and steps 4 through 7.
See [the Git tab guide](../../user/workspaces.md#git-tabs) for the controls and
[ADR 0063](../../adr/0063-git-tabs-and-interactive-repository-reads.md) for process and trust boundaries.

#### Rulings and limits

- The owner chose persistent approval, replacing the per-view rule of the first demonstration.
  A successful approval records a verified checkout and shared directory in private server state.
  Verified siblings inherit it even if they were created later. Directory replacement, clones and
  submodules require a new decision. Forgetting applies to the repository across windows. A list of
  approved strings alone would let a replacement inherit trust. Unstable filesystem IDs can cause
  extra prompts, a safer failure than running Git against an unchecked target.
- History actions follow the caption on the right. Refresh and More use icons. More contains the
  navigation toggle. Indented worktree rows keep one line and expose full paths on hover.
- File notifications supplement focus, explicit refresh and the five-second local resync. A visible
  checkout can hold a bounded set of nonrecursive watches. This favors prompt feedback for local
  edits and linked refs without exhausting system watches on a large checkout. A missed change in
  an unwatched directory can still cost one polling interval. Measure on large mounts before
  expanding the watch set. Completed operations also refresh affected terminal context.
- Review and application use separate workers and share a server-owned operation ID. Worktrees of
  the same repository serialize execution. Holding Git locks across review would block terminals
  and agents. A concurrent command can still win after revalidation, so Witty checks actual results.
  A stale selection or partial patch cannot widen the operation. File hashes use the remaining
  status deadline. A shorter budget lost evidence even on a small file under load.
- Commit and conflict drafts remain local to a window and checkout. A close warning protects
  unsubmitted changes. The owner can warn about a specific draft when moving a workspace.
  A different window only knows whether a workspace contains a Git tab. Its move warning can
  be unnecessary for a clean tab, but sending edit status on every draft change would expose
  activity to other clients. An encrypted draft store would need a separate retention decision. The
  running server retains recent results on detach. After a crash the next view starts from Git's
  operation markers. Replaying an ambiguous command could duplicate a commit or remote update.
- Init and clone reserve a new directory. Reusing an existing empty directory would require
  distinguishing user files from partial clone output on interruption. Background fetch needs a
  reviewed peer, skips pruning and cannot prompt. Scheduled contact starts only after the initial
  fetch succeeds. Push checks the actual advertised destination and verifies it again afterward.
  Basing consent on a local tracking ref would let a background fetch move the lease.

#### Verification

- Disposable status tests compare exact index, checkout and commit bytes for partially staged
  files, CRLF, missing final newlines and renames. They cover an unborn branch, locks, a failed
  hook, delayed hashing and stale index or working content. Separate repositories exercise
  checkout blockers, stash movement, protected refs, linked worktree occupancy and pruning.
- Server tests exercise a review across two windows, a live operation surviving detach, single-use
  prompts and a conflict started in Git. Saving, reloading, staging and continuing use separate
  requests. Outside edits invalidate the ticket. Notifications coalesce a burst and rearm on
  refresh. Other tests cover a changed branch from a linked checkout and a terminal index update.
- Two clones and a local bare remote exercise a pull conflict, resolution and push. A competing
  update survives a stale lease. Helper, cancellation and address tests use local fixtures. No
  public host, personal credentials or live hosting account participates.
- A Linux desktop session with an isolated home staged one new line in a partly staged file,
  checked the index out of band, staged the rest and committed. The session switched worktrees,
  opened an adjacent view, created a branch and pushed a new destination to a disposable bare
  repository. The remote tip matched the reviewed commit. Both checkouts reopened after restart
  without prompting. A later SSH-signed commit verified with Git. Forgetting from one checkout
  made both request approval again. The picker limit was also tested across server restarts.
- Before integrating the new workspace move commands, the workspace gate passed 8,294 Rust
  tests and 391 script checks with 53 Rust tests ignored. The focus test first reproduced
  a picker missing an approval in another window, then passed for both tab and window changes.

### History repair and local tools · 2026-12-18

The owner requested steps 8 and 9 with the repository manager omitted. The existing picker
remains. Favorites, groups, cross-repository search, summaries, statistics and a recent-workspace
dashboard are out of scope. Hosting and agent integration remain in step 10.

#### Rulings and limits

- Wire version 41 extends the reviewed commands with typed history, recovery, extension and
  local requests. One change to the version covers these dependent request and reply variants.
  A raw todo editor would allow arbitrary commands. The worker instead rebuilds a first-parent
  range, checks every original ID exactly once and emits only supported instructions. Keep the
  64-commit and 8 KiB message limits until a larger plan has a bounded editor and review.
  Replaying a two-parent merge can require resolving its conflicts again. Other merge shapes
  need their own topology checks before they can be enabled.
- Native rebase and bisect state supports reopening. Reset, split and rebase create local
  recovery refs without overwriting another target. These keep objects alive. Automatic removal
  could abandon the user's last copy and needs an explicit retention decision. Split creates
  two commits by path using a private index, preserves the author and final tree, and skips
  commit hooks and the original signature. Staged patch import checks both index and working
  files. Patch exchange is limited to 512 KiB.
- A repository cannot provide action definitions through tracked settings. The user's private
  versioned settings share the common-directory identity across worktrees. One scope selects
  each action's inputs and each argument occupies a separate line. File editors compare exact
  contents and check the target stamp before replacement. Identity profiles apply to the Witty
  commit editor. Hosting-specific issue discovery remains separate from numeric HTTPS links.
- Reuse the locked image decoder with only PNG and JPEG enabled here. Check dimensions before
  decoding on a worker. Each side takes at most 7 MiB input, 8,192 pixels per axis and 16 million
  pixels overall. The window gets at most 512 × 512 RGBA pixels per side. ZIP export keeps
  up to 15 MiB of reviewed output in the server's operation budget. Larger exports would need
  streaming with a separate lifetime for a private temporary file.

#### Verification

- Disposable checkouts exercise replay, conflict resolution, a new client at an Edit stop,
  native continue and abort, old-tip recovery, exact final trees, protected and hidden paths,
  reordered merges, patch exchange, a known regression, skipped revisions and bisect reset.
- A linked parent and submodule fixture checks separate approval and returning to the parent.
  Signature checks use a disposable SSH key. Stand-in Git LFS and git-flow helpers exercise
  arguments, endpoint and lock failures and missing programs without a hosting account.
- Server and adapter tests cover stale editors, linked profiles, a real commit, private diff
  copies, unusual filename bytes passed as one argument, oversized image rejection and ZIP
  destination collisions. Headless UI tests cover narrow dialogs, dirty drafts and selection
  changes. These checks do not exercise a live LFS service or a desktop diff program.

## Delivery sequence

Each numbered step ends with a working tree that builds. Within a step land small end-to-end
changes. Keep changes that require each other to compile together. Carry the failure cases below
into tests before enabling the actions.

### 0 · Check the contracts and define parity

- [x] At the implementation base, check current plans, open issues and the pinned toolchain and
      crates. Trace a tab from `witty-core/src/model.rs` through `witty-server/src/view.rs`,
      `witty-protocol/src/messages/views.rs` and `witty-ui`. Trace save, restore, upgrade and
      shutdown separately. Search for assumptions about `focused`, `layout`, terminal counts,
      `should_exit` and empty workspaces. Paths under crate names here are relative to `crates/`.
- [x] Review [engineering standards](../../engineering/standards.md), ADRs 0028, 0029, 0034,
      0044, 0051, 0053, 0055, 0057, 0058 and 0060. Check the installed Git's formats and optional
      capabilities in disposable repos. Record decisions on tab ownership, trust, process lifetime
      and compatibility in ADRs numbered at landing.
- [x] Compare [Fork's overview](https://git-fork.com/), [Windows notes](https://git-fork.com/releasenoteswin)
      and [Mac notes](https://git-fork.com/releasenotes). Record the reference releases, platform
      differences and a checklist of user actions, each mapped to a step and an acceptance scenario.
      Include context menus, shortcuts and recovery paths. Track differences explicitly as the
      reference changes. Reuse Witty workspaces and palette for grouping and quick launch.

### 1 · Make Git a native tab

- [x] Introduce the two tab kinds across the core, server, protocol, UI, Overview, tray and saved
      layouts. Support an unbound picker and bound targets. Give Git tabs real tab IDs and zero
      PTYs, terminal sessions, keeper descriptors or Recently closed terminal entries. Give tab
      counts their own limits and recheck worst-case workspace and Overview frame sizes.
- [x] Implement open, focus, rename, reorder, move, tear off where allowed, close, detach and
      reattach. Preserve mode-specific last-tab behavior and scratch close checks. A workspace with
      only Git tabs remains usable after its last shell exits. Keep terminal-based repo adoption
      independent of Git tabs. Never send a Git keystroke, paste, resize or focus event to a hidden
      shell. Respect the scratch overlay, dialogs, IME and global shortcuts.
- [x] Version the wire and pin bytes under the compatibility policy in force. Migrate old layouts
      as terminal tabs. Save target, order, active tab and lightweight view preferences. Restore a
      missing or changed target as a reconnect prompt. Save detached Git-only layouts before idle
      server exit. Restore them without spawning a shell or running Git operations in the background.

**Exit check** — With a test target, move a Git tab between two windows, close the last terminal, restart,
reattach, open a shell there and close the workspace. Check terminal counts, active selection, saved IDs,
no extra processes and no keystrokes reaching the old window.

### 2 · Connect the selected worktree and show live status

- [x] Use `GitContext` as a candidate. Resolve and validate the common directory, per-worktree Git
      directory and root on the server. Keep index, HEAD, operation state and selections isolated
      across worktrees. Handle bare, nested and submodule repositories, symlinks, detached and
      unborn HEADs, missing Git, unavailable mounts and ownership refusals. A bare repo offers
      history and refs with worktree-only actions disabled.
- [x] Put pure identity and intent types in `witty-core`, the narrow service port beside its types,
      CLI execution and parsing in a proposed `witty-git` adapter, orchestration in `witty-server`
      and composition in `apps/server`. Keep `witty-context` responsible for terminal labels.
      Audit its runner for reusable process safeguards. Give interactive operations independent
      queues and deadlines so a long fetch cannot starve context discovery or another repository.
- [x] Bind requests to the attached workspace, tab, validated target, request ID and generation.
      Reject stale or cross-window actions on the server. Send capped summaries, then requested
      pages or chunks with backpressure. Supersede old reads, release subscriptions on detach and
      discard late replies. Keep Git, filesystem access, heavy parsing and waits off the UI,
      router and PTY loops.
- [x] Populate Working Copy, branch, upstream counts and worktrees from machine-readable
      [status](https://git-scm.com/docs/git-status) and [worktree](https://git-scm.com/docs/git-worktree)
      output. Refresh on focus, on request and every five seconds while visible and focused.
      Stop polling when the view is detached.
- [x] Refresh after a write and coalesce filesystem events. Cover shared refs and per-worktree
      changes. Recover from dropped events by resyncing. Notify terminal context after a branch change.

**Exit check** — Two linked worktrees show different indexes. An external edit and checkout refresh
the correct views. A delayed reply after a tab move cannot overwrite newer state. A stuck Git process
leaves another window's terminal interactive.

### 3 · Review history and changes

- [x] First ship a narrow path through both views. Show status, an unstaged and staged text diff,
      a first page of graph rows, commit details and the selected commit’s diff. Include the
      worktree switch and return to terminal. Verify the two-agent demonstration before expanding
      search, comparison and file tools.
- [x] Page a topologically ordered graph with stable lanes across page boundaries, refs, HEAD,
      tags, stashes, author, date and subject. Freeze the revision tips for a walk. Offer refresh
      when they move. Add branch, author, date, path, message and object ID search, pinned refs,
      commit details, tree browsing, two-revision and merge-base comparisons.
- [x] Build one diff viewer for unstaged, staged, untracked, commit, compare and stash views.
      Include unified and split modes, line numbers, intraline highlights, context expansion,
      whitespace controls, search, copy, syntax coloring and open in editor. Show renames, mode
      changes, binary files, symlinks and submodule pointers accurately. Cap previews and let the
      user request more. Show when a result is incomplete.
- [x] Add file and folder history, rename following where meaningful, blame with parent navigation,
      and return to the originating selection. Compute graph rows and diff data off the render path.
      Keep only a bounded working set of pages and render visible rows.

**Exit check** — Complete the first demonstration. Trace a renamed line through a merge, compare
both parents and return to the same graph row. Check a merge spanning pages, an empty repo, a
shallow boundary, long lines, large binaries and a history rewritten during paging against Git.

### 4 · Stage exactly what was reviewed and commit it

- [x] Start the write coordinator here. Preview the affected worktree, paths, refs and consequences.
      Revalidate after queueing and confirmation. Check relevant HEAD, index entries and working
      content against the reviewed snapshot. Refuse stale intent and offer a fresh diff. Use Git's
      own lock and expected-value checks where available. Witty cannot exclude terminal or agent
      writes between the final check and execution. Reconcile actual state after every outcome.
- [x] Deliver whole-file and bulk stage, unstage and discard first. Separate tracked edits from
      deleting untracked files. Require explicit destructive confirmation showing paths and loss.
      Then add hunk and line actions. Build patches from original bytes and a full-context source
      diff, independent of presentation settings. Check applicability and use index-only
      [patch application](https://git-scm.com/docs/git-apply) for partial staging. Reject unsupported
      selections with a reason. Never broaden a failed line action to the whole file.
- [x] Add commit, amend with diff preview, templates, recent messages, identity, sign-off and
      signing. Retain drafts by tab and worktree across switches and failed hooks. Keep unsent
      text out of layouts and logs. Warn before losing drafts. Show actual hook failures, changed
      files and resulting commit ID. Refresh after hooks even on failure.

**Exit check** — Stage two nonadjacent lines in a partially staged file. Verify index blobs,
working bytes and final commit independently. Repeat with CRLF, no trailing newline, a rename,
unborn HEAD, an agent edit after selection, a stale index lock and a rejecting hook. Preserve all
unselected changes. An ambiguous timeout never retries a commit.

### 5 · Manage refs, stashes and worktrees

- [x] Add create, rename, switch, track, compare and delete where applicable for local branches,
      remote-tracking refs and tags. Include detached checkout, annotated and signed tags, branch
      protection preferences and branch occupancy in other worktrees. Show dirty checkout blockers
      with explicit commit or stash choices.
- [x] Support stash selection, naming, untracked files, inspect and drop.
      Identify the reviewed stash by object and recheck its current position before acting.
- [x] Add worktree list, create from local or remote branch, open, lock, unlock, move, remove and
      prune preview. Offer **New Terminal Here** after creation. Check other Witty tabs, agents,
      changes, locks and submodules before removal. Never terminate an agent implicitly.

**Exit check** — Create a second checkout, see where its branch is in use, inspect a stash
from both worktrees and check its diff. Insert another stash from a shell before drop and
verify the wrong entry cannot be deleted. Refuse unsafe removal and handle external removal.

### 6 · Resolve conflicts and integrate changes

- [x] Discover in-progress merges, rebases, cherry-picks, reverts and stash conflicts, including
      operations started outside Witty. Show the operation and permitted next actions on reopening.
- [x] Build a three-way resolver with base, both sides and editable result. Label sources with
      actual roles and revisions, especially during rebase. Allow accepting either side or both
      per block, manual edits and an external merge tool. Handle missing stages, delete/modify,
      rename, binary, mode and submodule conflicts. Recheck file and stage identities before saving.
      Keep saving a result separate from marking it resolved.
- [x] Enable stash apply, pop and branch, merge, fast-forward, squash merge, ordinary rebase,
      cherry-pick and revert, including sequences. Show continue, skip and abort only where supported,
      with consequences and current progress. Check Git's operation state after each transition.

**Exit check** — Start a conflict in a terminal, resolve one block in Witty, detach and finish
from a second window. Exercise abort and continue for merge and rebase, an external resolution
during editing and a conflicting pop that leaves the stash intact.

### 7 · Work with remotes

- [x] Add repository open, init and clone with destination checks, recent repositories, remote
      add/edit/remove, fetch, prune, pull and push. Show upstream, incoming/outgoing commits,
      explicit pull strategy and push source/destination including tags and new branches.
- [x] Integrate configured credential helpers, SSH agent, host verification and signing prompts
      through a bounded interaction with the initiating window. Support cancel and actionable
      errors for missing helpers, declined trust and expired credentials. Add optional background
      fetch only by opt-in with no interactive prompts.
- [x] Preview remote ref deletion and rewritten history. Use an
      [explicit expected remote object ID](https://git-scm.com/docs/git-push) for a force-with-lease
      push. A changed remote requires review. On connection loss verify the remote before retrying.

**Exit check** — Use two clones and a temporary bare remote. Publish a branch, diverge, resolve
a pull conflict and push. Race another push and background fetch against a reviewed lease. Verify
the competing commit survives. Check failed authentication, offline mode and cancelled clone
without deleting pre-existing files. This completes the daily-use milestone.

### 8 · Rewrite and recover history

- [x] Implement visual interactive rebase with reorder, pick, edit, reword, squash, fixup, drop,
      autosquash, preview and recovery. Validate the proposed sequence against the selected range.
      Preserve merge topology when supported and explain unsupported plans before starting.
- [x] Add commit splitting, patch export/import with applicability preview, soft/mixed/hard reset,
      reflog and lost-commit recovery to a new branch, and a guided bisect with good/bad/skip/reset.
      Expose the old tip and a recovery ref before destructive history edits. Explain which
      uncommitted changes cannot be recovered from a ref.

**Exit check** — Rewrite a series, interrupt at a conflict, reopen and continue. Recover the
original tip and compare trees. Bisect a known regression, skip a revision and restore the start.

### 9 · Complete local repository tools

The owner excluded the repository manager from this step. Keep the existing picker.

- [x] Add per-repository settings, identity profiles, ignore and
      attribute editing, issue links, external diff tools and user-defined actions with explicit
      scope and arguments. Keep executable actions under user control.
- [x] Add image comparison with bounded decoding, archive/export, submodule init/update/sync and
      parent navigation, Git LFS tracking, fetch/pull and locks, signature inspection and Git-flow
      operations. Detect missing tools and explain how to enable each capability.

**Exit check** — Open a submodule inside a linked checkout and return to its parent diff. Exercise
a missing LFS tool, a locked object, an oversized image and a custom action with an unusual path.
Check that a second checkout gets shared repo settings and its own view state.

### 10 · Integrate hosting and agents

- [ ] Give GitHub, GitLab and Bitbucket separate provider adapters, including configurable hosts.
      Support account selection, repository discovery, clone, create and explicitly confirmed
      remote repository deletion where available. Keep removing a local remote clearly distinct.
      Add issue and pull/merge request lists, filters, creation, checkout, browser links and
      GitHub notifications. Scope credentials to the host and account. Handle revoked access,
      pagination and rate limits. Local Git stays usable offline.
- [ ] Offer review and commit-message suggestions through Witty's agent controls. Preview the
      exact selection and destination before sharing content. Suggestions remain editable and
      cannot authorize a commit, push or rewrite.

**Exit check** — With simulated providers, switch accounts across two hosts, open a request,
lose authorization and continue local work. Verify wrong-host credentials, unsolicited agent
input and accidental remote deletion are all prevented.

## Safeguards that apply from the first Git command

- Follow [Git's repository trust guidance](https://git-scm.com/docs/git#_security). Show the local
  target and obtain trust before the Git tab executes repository-controlled behavior. Treat terminal
  escape sequences, restored paths and repository text as untrusted input. Respect `safe.directory`.
  Revalidate on replacement. Never weaken user-wide Git settings. Keep automatic terminal context
  discovery within its existing restricted contract.
- Use typed operations and argument vectors. Validate refs, separate options, use literal pathspecs
  and preserve exact path bytes behind escaped display labels. Refuse ambiguous or unrepresentable
  targets. Bound subprocess output, time, concurrency, queued pages and decoded media. Disable
  pagers, optional locks, external diff, text conversion, prompts and lazy network fetches for
  background reads where applicable. Treat hooks, filters, helpers and external tools as execution.
  Exclude credentials, file bodies, message drafts and sensitive URLs from diagnostics.
- Give writes operation IDs and server-owned progress. Closing a tab cancels its reads. Warn on
  active writes and keep the server alive to finish them. Retain the result for reattach. Prompt loss fails
  safely. Drain writes before planned upgrade or shutdown. On crash or forced interruption, inspect
  state before offering recovery. Never replay writes, delete a lock automatically or imply that
  cancelling a process reversed its effects.

## Verification throughout implementation

Start with the existing tests below. Check names at the execution base. Use only synthetic
repositories with isolated Git configuration and disposable remotes. Build missing fixtures
alongside the first feature that needs them.

| State needed | Existing starting point | Extend it to prove |
| --- | --- | --- |
| Two windows, a moved tab and a last exit | `witty-server/tests/workspaces.rs` · `move_tab_to_a_workspace_shown_in_another_window`, `exit_in_the_last_tab_in_single_mode_shows_the_detached_workspace` | The Git tab survives a shell exit. Closing the Git tab last switches exactly once. |
| Overview at capacity | `witty-server/src/overview_view.rs` · `no_workspace_is_listed_without_a_terminal`, `an_overview_over_the_cap_is_cut` | Represent valid Git-only workspaces. Distinguish them from truncation. |
| Persistent split and upgrade | `witty-server/tests/restore.rs` · `a_restart_restores_the_split_layout_detached_with_fresh_shells`, `tests/upgrade.rs` in the same crate · `the_state_part_sends_the_layout_each_screen_and_four_fds` | Old and mixed layouts restore. Only real terminals transfer screens. |
| Keyboard and wire boundaries | `witty-ui/src/ime/ui/tests.rs` · `the_input_method_serves_what_takes_text`, `tests/e2e/tests/connection.rs` · `typed_input_reaches_the_terminal`, `witty-protocol/tests/golden.rs` · `handshake_messages_are_frozen` | Text, IME and shortcuts reach exactly one target. Mixed views respect wire limits and handshake compatibility. |
| Live repository and worktree changes | `witty-context/tests/git.rs` · `worktrees_share_one_repo`, `submodule_is_its_own_repo`, `bare_repo_has_no_worktree` | Add a merge DAG, a second clone, byte-sensitive filenames, divergent indexes and conflicts. Check graph edges, refs, blobs and filesystem bytes independently. |
| Slow child and stale client | `witty-context/tests/fake_git_failures.rs` · `hung_git_is_killed_and_reaped`, `witty-server/tests/isolation.rs` · `input_for_another_windows_terminal_is_ignored`, `tests/flood_echo.rs` in that crate · `echo_beside_an_event_flood` | A blocked helper, oversize response or stale request neither executes another tab's command nor stops terminal input. |
| Consent when a window disappears | `witty-server/tests/agents/consent.rs` · `consent_request_held_until_terminal_shown` | A pending request cannot grant access after a switch, disconnect or target change. Add fake credential, signing and provider services for remote cases. |

## 11 · Release review

- [ ] Reconcile every action in the reference checklist with a working UI path and a demonstrated
      outcome. Record differences, unavailable capabilities and any owner rulings with their costs.
      Keep the review, daily-use and full-parity claims separate. Exercise keyboard-only navigation,
      small windows, both tab styles, high contrast, large histories and concurrent agent edits.
- [ ] At each milestone update [workspaces](../../user/workspaces.md), [keyboard](../../user/keyboard.md),
      [agents in worktrees](../../user/agents-in-worktrees.md) and the guide index. Distinguish
      automatic context probes from explicit Git actions as soon as the latter ship. Document
      auth, hooks, trust, recovery and the installed Git capabilities required by each feature.
- [ ] Follow [plan execution and retirement](../../rules/process/specs-and-plans.md). Show new tests
      failing before fixing, run focused tests and `scripts/check.sh` for implementation changes,
      record counts and preserve the normal owner-run release checks. Finish by reproducing the
      two-agent demonstration and daily-use scenario from a fresh workspace.
