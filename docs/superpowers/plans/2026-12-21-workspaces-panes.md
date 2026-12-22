# Run agents in worktrees and arrange their panes

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

Scope is the workspace portion of #19, plus #64 and pinned floating panes under #35.
Check the current
[workspace guide](../../user/workspaces.md) and [agent workflow](../../user/agents-in-worktrees.md).

## 1. Launch and review in the right checkout

- [x] Walk the existing Git sidebar, Working Copy, Terminals and profile launch paths. Start with
      `empty_worktree_shows_framed_card_with_new_terminal_cta` in `witty-ui/src/app/git/tests/terminals.rs`,
      `new_tab_from_git_respects_workspace_and_profile_directories` in `witty-server/tests/git/sidebar.rs`
      and `new_tab_in_another_repo_goes_to_that_repos_workspace` in `tests/auto_workspace_new_tab.rs`.
      Verify what already works with a linked checkout, a detached workspace and a fixed profile folder.
- [x] Review one flow for branch, base, configurable location and agent profile. Resolve conflicts
      between a fixed profile folder and the requested checkout explicitly. Reuse Git's review and
      trust checks. Test existing branches, colliding folders, changed repository identity, cancellation
      and repeated submission. Start the agent only after creation succeeds, in exactly that checkout.
      If launch fails, preserve the new worktree and offer recovery without creating it twice.
- [x] Confirm a user's route from activity to that checkout's changed files. Verify staged, unstaged
      and untracked changes and a switch mid-refresh. Decide with the owner whether the current Git
      view fulfills the beside-activity requirement or needs an additional surface. Use
      `edits_and_linked_branch_changes_each_wake_the_current_snapshot_once` in `tests/git/actions.rs`.
      Test removal there against `a_checkout_opened_in_another_workspace_blocks_confirmed_removal`
      and `commands_require_a_current_review_and_never_replay_a_confirmation`. Retain dirty warnings,
      Trash and active-worktree protections even for a shortcut.

## 2. Navigate and arrange terminals

- [x] For #64 agree on focus across uneven splits, ties, swaps, zoom, escape and the shortcuts and
      menu actions. In `witty-server/tests/session.rs` use `new_tab_split_close_reflected_in_workspace_view`
      and `set_ratio_persists_across_reattach`. Check nested asymmetric splits, a closed neighbor,
      window resize and detach while zoomed. Restore the prior split ratios and preserve terminal IDs.
      Verify `promote_pane_makes_a_tab_and_keeps_it_running` in `tests/promote_pane.rs` under zoom.
- [x] Settle stack membership, the active member, floating layer ownership, pinning, z-order and
      keyboard access before extending the layout model. Preserve the workspace scratch terminal.
      In `tests/windows.rs` start from `move_terminal_to_new_window_moves_only_that_pane` and
      `source_window_cannot_type_into_a_tab_it_gave_away`. Test tiny panes, hidden agents needing
      input, closing the last member, moving a pinned terminal and restoring focus. Verify layout
      consistency, ownership, snapshot size, upgrade and restoration together for each new structure.

## 3. Reuse layouts and start at login

- [x] Distinguish a reusable profile template from live recovery state (ADR-0034, ADR-0055).
      Review naming, referenced profiles, working folders, activity panel state and launch review.
      Check missing profiles, recursive references, partial launch, duplicates and edits to a template
      after launch. No transcript, session identity or pending command leaks into a new instance.
- [x] For optional login startup, agree on the opt-in Linux mechanism, disabling it and how an idle
      server behaves. Test simultaneous first window and login, no saved workspaces and an invalid
      layout. Use `a_restart_restores_the_split_layout_detached_with_fresh_shells` and
      `after_a_crash_a_held_command_runs_only_when_asked` in `witty-server/tests/restore.rs`.
      Verify the disabled default and no automatic rerun. Test against isolated desktop settings.

## 4. Broadcast deliberately

- [x] Review a visible opt-in and exit for tab and workspace scope. Decide eligibility for hidden
      terminals, permission prompts, held commands, scratch, Overview and newly created panes. Recommend
      a reviewed recipient set that never widens silently and cancels on ownership changes.
- [x] Use `paste_is_bracketed_by_the_engine` in `witty-server/tests/input.rs` and
      `source_window_cannot_type_into_a_tab_it_gave_away` for mixed terminal modes and a moved target.
      Verify once-only delivery per recipient, per-terminal encoding and paste checks, cancellation,
      loss of focus, reconnect and safe handling of a slow recipient. Verify ordinary typing after exit.
- [x] Run the affected model, Git, server, persistence, protocol and UI tests. Demonstrate two
      simultaneous worktrees with distinct profiles and a failed launch in a disposable repository.
      Update the workspace, keyboard and agent guides. Record which parts of #19 are complete and
      leave the issue open for work outside this phase.

## Workspace and pane controls

The owner approved A and B, including the existing Git tab for review. In C, the owner
approved current-tab broadcast, reusable named layouts, opt-in desktop startup with idle exit,
stack membership and tab-local floating panes with Pin and Dock.
New actions have no default key bindings.

### A. Start the profile from a reviewed checkout (#19)

```text
Git  /  New worktree
┌────────────────────────────────────────────────────────────┐
│ Branch      [ feature/agent-a                          ]   │
│ Based on    [ main                            6d8af30 ▾]   │
│ Folder      [ ~/harbor-agent-a                         ]   │
│ After creation    [ Start profile     ▾] [ Editor     ▾]   │
│                                                            │
│ Editor normally starts in ~/harbor.                        │
│ ☐ Use ~/harbor-agent-a for this launch only                │
│                                    [Cancel] [Review…]      │
└────────────────────────────────────────────────────────────┘

Worktree created     ~/harbor-agent-a
Editor could not start. Your checkout is still available.
[Open in Next Tab] [New Terminal Here] [Retry Editor]
```

The existing Git form checks out an available local branch or tracks a remote branch. The
result offers **Open in Next Tab** and **New Terminal Here**. A standard New Tab gives a
fixed profile folder and then a workspace folder precedence over the viewed worktree.

- Extend that form with a named local branch from a reviewed base and an optional
  profile. Keep creation alone available. Show the source commit and absolute destination on
  review. A conflicting fixed folder requires the visible one-time override. An unchecked
  override prevents a combined launch. Never rewrite the profile. Recheck the checkout before
  launch, including on retry. A failed launch must never submit another Git creation.
- Less work would add a profile picker only after creation. This keeps launch separate and
  avoids an automatic start but still needs explicit folder confirmation. Creating a branch
  from a local base would remain a separate operation.
- For review, keep **File → Open Git** from the agent's tab and **Go to Terminal** for the
  return trip. A second file list in the activity panel would allow simultaneous viewing
  at the cost of another refresh and selection lifecycle.

### B. Move around a split tab (#64)

```text
Pane menu / pane context menu               After Swap Right
┌──────────────────────┐                   ┌──────────┬──────┐
│ Zoom Pane            │                   │ Shell    │ Build│
│ Focus Pane         ▸ │                   ├──────────┤   ●  │
│ Swap Pane          ▸ │ Left · Right      │ Review   │      │
│ Promote Pane to Tab  │ Up · Down         │          ├──────┤
└──────────────────────┘                   │          │ Logs │
                                           └──────────┴──────┘

Zoomed view    Build                       [Restore Panes]
```

- Keep Alt+arrows for focus. Choose the pane sharing the longest edge in that direction.
  Resolve equal lengths in reading order and stop at the tab boundary. Use the same target
  for Swap. Keep focus on the same terminal. Swapping split subtrees instead would change
  adjacent panes and their geometry. Edge actions with no target should be unavailable.
- Use Pane menu, context menu and palette actions for zoom and swap with configurable
  shortcuts left unbound. New default chords would take keys from programs.
- Use a temporary zoom in the window. Leave the saved split tree intact. **Restore Panes**
  and the same zoom action return to it. Pass Escape to the terminal as usual. Exit zoom before
  a split, swap or selection of another pane, and on tab change, detach, closure or promotion.
  Persistent zoom would need explicit ownership and restore rules. Hidden panes still need
  attention indicators.

### C. Decisions that affect ownership (#19, #35)

- Keep scratch independent. A stack has one visible member per split slot. A
  floating pane belongs to one tab, with Pin and Dock controls. Focusing a
  member reveals it and raises it within its layer. A move to another tab or
  workspace leaves the old group and pin behind.
- Keep reusable layouts separate from recovery. Save named profiles and folders,
  show the launch review and omit session IDs, transcripts and pending commands.
  Missing profiles block launch. Linux desktop startup stays off by default and
  the opt-in entry uses idle exit.
- Broadcast to selected recipients in the current tab only. Exclude prompts,
  held commands, hidden terminals and scratch. Cancel on focus, membership or
  ownership changes, disconnect and opening Overview. Each recipient gets its
  own input and paste encoding.

```text
Broadcast input    Current tab         2 selected
☑ Build     ☑ Tests     ☐ Review     – Permission requested
                                   [Cancel] [Start broadcast]
Broadcasting to Build and Tests              [Stop broadcast]
```

## Execution record

At `8532dfa54`, `gh issue view` and the milestone lists showed #19, #35 and #64 still open.
#19 includes CLI control outside this phase. #35 distinguishes per-tab layers from scratch.
The checks below record the starting behavior before the combined launch and pane controls.

### Existing behavior checked

- `crates/witty-ui/src/app/git/manage/trees.rs` and `git/write/controls.rs` cover worktree
  selection, review and the actions on the result. `crates/witty-git/src/manage/trees.rs`
  verifies the destination and branch. The Git sidebar and Terminals views already provide
  checkout-specific navigation. At the start, a fixed profile folder could redirect an agent
  away from the reviewed checkout.
- The new scripted server check used two linked checkouts and separate profiles. Deliberately
  retrying in the wrong checkout failed the folder assertion. With the correct destination,
  both terminals kept their original IDs, profiles and launch directories after detach and
  reattach. A simulated status 127 left the staged file intact. This checks the existing
  launch route and a manual retry. It does not exercise an installed agent or a combined
  creation and launch action.
- `cargo test -p witty-server` across `git`, `auto_workspace_new_tab`, `input`, `promote_pane`,
  `restore`, `session` and `windows` passed 118 tests including the linked profile case.
  These include ownership on move, ratio retention on reattach, promotion without restart,
  separate linked worktree indexes, a changed checkout during review, a blocked removal,
  detached restore and explicit permission to rerun a held command. No broadcast, zoom or
  pinned pane behavior was exercised.
- The `worktrees` filter in `witty-git` passed 22 tests, including staged and unstaged
  changes, untracked files, identity checks, destination conflicts and removal protections.
  The Git Terminals UI passed all five focused tests. Persistence and protocol passed
  304 tests, including the golden messages and handoff checks. No failures in these runs.
- `crates/witty-ui/src/app/keys/focus.rs` already uses `Layout::neighbor` for directional
  focus. Keep that behavior available independently of swap and zoom decisions.

### Model change for #64

`Model::swap_panes` accepts two distinct terminal IDs in one active tab of the named workspace.
It borrows both leaves before changing either. A missing, moved or closed target, scratch,
Git tab or inactive tab cannot cause a partial swap. A valid swap sends one workspace change.
No process restarts and no ratio, focus ID or terminal metadata is rewritten. The server
checks that the requesting window owns the workspace and the reviewed tab is active.
The pure model accepts an explicit pair so the choice of neighbor or menu action can change
without changing the saved representation.

- Two initial swap tests failed with no action. Reporting a spurious change failed all three
  initial tests, including the stale request. Deliberately resetting the ratio exposed two
  failures in the four swap tests. Restoring the original geometry passed all four, including
  a tie after closing a neighbor, a resized viewport, promotion and detached restore with
  the same terminal IDs. The full `witty-core` run passed 486 unit tests
  and two documentation tests. Clippy passed for all core targets and the server Git
  test. Core docs built with warnings denied. Across these focused runs 937 tests passed
  with no failures. The workspace gate and landing are separate checks.


### Approved changes checked

- A adds a named branch from a local base to the existing Git form. Two new tests first
  rejected the valid local checkout, then passed with the reviewed commit as the new base.
  The optional profile needs a one-time override for a conflicting fixed folder. Creation,
  revalidation and launch are separate steps. Retry checks the checkout and profile again
  and never resubmits creation. Launch errors use the existing notices. The server does not
  send a separate profile-start acknowledgement, so Retry is available after the attempt.
- B uses the existing focus rules for swapping two terminal IDs. Three server promotion and
  swap tests passed, including stale and cross-window requests. The valid swap failed first
  against a no-op route. The new wire pin failed against the previous version, then all
  39 protocol golden tests passed. The saved representation is unchanged.
- 193 focused UI tests passed, including the reviewed launch and Retry click, focus and
  zoom, right-click Swap Pane and Restore Panes. The Restore test initially used a one-second
  pointer press that exceeded the click threshold. The rerun uses the same timing as other
  pointer tests. The owner kept existing shortcut defaults and the Git tab for review.

### Login startup

- The owner chose a Linux desktop entry with idle exit. The Workspaces checkbox changes the
  entry immediately, independently of the TOML draft. Off by default. Choosing an absolute
  sibling executable keeps login independent of the desktop PATH. Paths containing control
  characters or desktop expansion syntax are refused. A relocated installation or a modified
  entry needs manual review. Reading Settings creates nothing. Disabling checks the owner's
  file, its exact bytes and file stamp before removal.
- The first file tests lacked an entry manager. Three isolated entry tests now pass, including
  quoted spaces, rejection of a link and protection of a modified entry. A headless dialog test
  turns the checkbox on and off while keeping the config draft clean. No real desktop settings
  were changed.
- The normal server already restores detached, holds commands and exits when empty. Independent
  builds left a stale keeper while the model changed. Building the keeper and server in one
  invocation passed the two-starter race, idle exit with missing or malformed layouts, detached
  restore and held-command checks. All four use disposable state and sockets.


### Broadcast, layouts and pane layers

- Current-tab broadcast starts with an unchecked list. Each event includes the entire
  reviewed tab. Both ends exclude held commands, hidden members and Needs You. The server
  test first lacked the message, then passed for focus loss, a second window, duplicate
  receivers and mixed bracketed and plain input. Four headless tests passed, including the
  Stop broadcast button and cancellation of a paste dialog.
- The template catalog and model tests initially lacked the save and launch operations.
  Locked saves preserve other entries and reject duplicate names. The launch test then
  confirmed split ratios, fresh IDs, no mutation on invalid trees and distinct instances.
  The UI preview and missing-profile checks passed. The server check verified absolute
  pane folders, names, activity panel choices and a rejected duplicate launch.
- The pane model test initially lacked stack and float operations. All six focused model
  tests now pass, including closure, promotion and restore. The saved-layout codec advanced
  to version 6. All 24 focused persistence checks passed with the old-layout fixture.
  Five scripted server tests passed, including hidden-member exclusion during broadcast,
  layer ownership, pinning and docking. Protocol golden and exhaustive variants passed.
  [ADR-0068](../../adr/0068-workspace-templates-layers-and-broadcast.md) records the design.
- 389 focused headless checks passed, including the Overview and layered pane
  controls. The largest Overview test caught a duplicate working directory that
  put its frame above 64 MiB. The Overview now uses the terminal view’s folder.
  An aggregate limit test first allowed too many layer entries across tabs.
  All 34 cap checks passed after bounding the total layout and layer counts.
- Two further launch tests caught stale folder consent and a changed checkout between
  validation and dispatch. The review now checks the destination again and a newer
  snapshot can still revoke a ready launch. All 49 focused Git UI cases passed.
- After updating the Overview pin, all 39 golden, eight external construction and
  three variant tests passed. Clippy with warnings denied passed for the libraries
  and tests of core, persistence, server, protocol and UI. Formatting passed.

### Isolated window check

A branch client ran against its own server and keeper on a private Xvfb display
with disposable home, settings, runtime and session bus. The check started in a
fresh shell, split twice, stacked two members and switched the active member.
The third shell floated above the stack. Pin changed to Unpin. Zoom and Restore
Panes worked from the menu and the restore button. Dock restored the split.

Save Layout and Open Layout showed split percentages, folders, profiles, activity,
active stack member and pin state. Review preceded Start workspace. Two launches
produced fresh terminals and preserved the pinned float. The second launch kept
the second member active. The broadcast checklist disabled the hidden member.
Typing three letters reached both selected shells once. After Stop broadcast, the
next two letters reached only the focused shell. The hidden shell remained empty.

The window log recorded X11 font-setting and monitor-size warnings. The server
log showed no warnings. The sandbox was shut down. This check used shell profiles.
It did not exercise desktop login, two real agents in simultaneous worktrees,
deliberate PTY backpressure, or a live upgrade. The scripted server checks and
model tests above cover the corresponding subset of those paths.

### Combined checks

- The first attempt to create a named branch from a local base in a private window
  stopped at the protocol validator. One failing case reproduced it. All six worktree
  validation checks passed after allowing the same local and remote bases as Git.
  In a disposable repository, two profile launches created branches from the local
  main branch and ran in their own worktrees. A missing executable returned 127.
  Retry after repairing the executable started the second profile without changing
  the Git worktree list. Both processes were alive with the intended branches and
  folders. The profiles used small local helpers in place of agents.
- With equal background colors a screenshot showed no boundary below the title of
  a floating pane. After adding an outline, the edge check found a distinct color.
  A second run checked the active member and pinned float in a fresh workspace.
  During broadcast the two visible shells received `abc`, then only the focused
  shell received `xy` after Stop. The hidden member received no input.
- The scripted handoff test decoded the active stack member, pinned float, terminal
  IDs and all three screens from the transfer. The broadcast test kept the first
  reader stalled until the second received the expected bytes. Both passed. The
  scripted reader models a busy shell with an input queue. Kernel saturation remains untested.
- The full action table grew from 69 to 81 entries, leaving the default bindings
  unchanged. The fixed submenus test initially omitted Focus Pane and Swap Pane.
  The shortcut groups test still expected the four Focus actions under Other.
  Five focused menu, shortcut and settings frame checks passed after updating
  the expectations and verifying all four directions in the Pane group.
- The owner chose automatic placement for #35. Floating panes use 60% of each tab
  dimension. Title bars repeat after five positions. Use the pane list to raise a
  covered terminal. The workspace guide documents this limit. #19 remains open for
  work outside this phase, including the CLI.
- Before integration the workspace gate passed 8,976 Rust tests and 413 script checks,
  with 56 ignored Rust tests and no failures.
