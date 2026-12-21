# Run agents in worktrees and arrange their panes

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

Scope is the workspace portion of #19, plus #64 and pinned floating panes under #35.
The [agent control plan](2026-12-21-agent-control.md) owns CLI control. Check the current
[workspace guide](../../user/workspaces.md) and [agent workflow](../../user/agents-in-worktrees.md).

## 1. Launch and review in the right checkout

- [ ] Walk the existing Git sidebar, Working Copy, Terminals and profile launch paths. Start with
      `empty_worktree_shows_framed_card_with_new_terminal_cta` in `witty-ui/src/app/git/tests/terminals.rs`,
      `new_tab_from_git_respects_workspace_and_profile_directories` in `witty-server/tests/git/sidebar.rs`
      and `new_tab_in_another_repo_goes_to_that_repos_workspace` in `tests/auto_workspace_new_tab.rs`.
      Verify what already works with a linked checkout, a detached workspace and a fixed profile folder.
- [ ] Review one flow for branch, base, configurable location and agent profile. Resolve conflicts
      between a fixed profile folder and the requested checkout explicitly. Reuse Git's review and
      trust checks. Test existing branches, colliding folders, changed repository identity, cancellation
      and repeated submission. Start the agent only after creation succeeds, in exactly that checkout.
      If launch fails, preserve the new worktree and offer recovery without creating it twice.
- [ ] Confirm a user's route from activity to that checkout's changed files. Verify staged, unstaged
      and untracked changes and a switch mid-refresh. Decide with the owner whether the current Git
      view fulfills the beside-activity requirement or needs an additional surface. Use
      `edits_and_linked_branch_changes_each_wake_the_current_snapshot_once` in `tests/git/actions.rs`.
      Test removal there against `a_checkout_opened_in_another_workspace_blocks_confirmed_removal`
      and `commands_require_a_current_review_and_never_replay_a_confirmation`. Retain dirty warnings,
      Trash and active-worktree protections even for a shortcut.

## 2. Navigate and arrange terminals

- [ ] For #64 agree on focus across uneven splits, ties, swaps, zoom, escape and the shortcuts and
      menu actions. In `witty-server/tests/session.rs` use `new_tab_split_close_reflected_in_workspace_view`
      and `set_ratio_persists_across_reattach`. Check nested asymmetric splits, a closed neighbor,
      window resize and detach while zoomed. Restore the prior split ratios and preserve terminal IDs.
      Verify `promote_pane_makes_a_tab_and_keeps_it_running` in `tests/promote_pane.rs` under zoom.
- [ ] Settle stack membership, the active member, floating layer ownership, pinning, z-order and
      keyboard access before extending the layout model. Preserve the workspace scratch terminal.
      In `tests/windows.rs` start from `move_terminal_to_new_window_moves_only_that_pane` and
      `source_window_cannot_type_into_a_tab_it_gave_away`. Test tiny panes, hidden agents needing
      input, closing the last member, moving a pinned terminal and restoring focus. Verify layout
      consistency, ownership, snapshot size, upgrade and restoration together for each new structure.

## 3. Reuse layouts and start at login

- [ ] Distinguish a reusable profile template from live recovery state (ADR-0034, ADR-0055).
      Review naming, referenced profiles, working folders, activity panel state and launch review.
      Check missing profiles, recursive references, partial launch, duplicates and edits to a template
      after launch. No transcript, session identity or pending command leaks into a new instance.
- [ ] For optional login startup, agree on the opt-in Linux mechanism, disabling it and how an idle
      server behaves. Test simultaneous first window and login, no saved workspaces and an invalid
      layout. Use `a_restart_restores_the_split_layout_detached_with_fresh_shells` and
      `after_a_crash_a_held_command_runs_only_when_asked` in `witty-server/tests/restore.rs`.
      Verify the disabled default and no automatic rerun. Test against isolated desktop settings.

## 4. Broadcast deliberately

- [ ] Review a visible opt-in and exit for tab and workspace scope. Decide eligibility for hidden
      terminals, permission prompts, held commands, scratch, Overview and newly created panes. Recommend
      a reviewed recipient set that never widens silently and cancels on ownership changes.
- [ ] Use `paste_is_bracketed_by_the_engine` in `witty-server/tests/input.rs` and
      `source_window_cannot_type_into_a_tab_it_gave_away` for mixed terminal modes and a moved target.
      Verify once-only delivery per recipient, per-terminal encoding and paste checks, cancellation,
      loss of focus, reconnect and safe handling of a slow recipient. Verify ordinary typing after exit.
- [ ] Run the affected model, Git, server, persistence, protocol and UI tests. Demonstrate two
      simultaneous worktrees with distinct profiles and a failed launch in a disposable repository.
      Update the workspace, keyboard and agent guides. Reconcile #19 with the CLI work before closure.
