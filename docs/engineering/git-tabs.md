# Git tab guidelines

Use the [workspace guide](../user/workspaces.md#git-tabs) for the available commands and
[ADR 0063](../adr/0063-git-tabs-and-interactive-repository-reads.md) for the server contract.

## Layout and interaction

- Keep **Working Copy**, **History**, **Terminals** and **Hosting** together above a divider, then the
  filter and repository lists, starting with **Worktrees**. Put the branch, upstream counts,
  Fetch, Pull, Push, Refresh and More in the right panel. Keep Stash beside Commit.
- Start the sidebar at 350 logical points. Save a resize by workspace ID in client preferences.
  Cap its displayed width at 32% of the available width. A window resize must preserve the
  saved preference. Move navigation into More below 875 points.
- Use the shared Git row layout. Navigation rows take 40 points, section headings 28,
  repository items 24, file rows 22 and graph rows 26. Indent each child level by 12.
  Reserve the marker column for a check or disclosure arrow so icons and names align.
  Empty groups have no arrow or placeholder. Keep paths on one line with the full value on hover.
- Use a four-point spacing grid with 8–12 points of outer padding. Keep headings at 14 points,
  labels at 13 and secondary text at 12. Reserve monospace for IDs, status codes and source.
  Use the theme's Git surfaces, thin pane borders and a six-point grab radius for splitters.
  Pair the selection edge with a separate focus outline. Show file status letters.
  Branch labels follow the graph line color. Tags invert the branch colors and use the line
  color for the tag icon and border. Give the starred default branch priority when collapsing excess
  labels into a count. The row tooltip includes the complete set of labels.
- Keep the graph in place when switching among Commit, Changes and File Tree. Browsing a
  revision never checks it out. A worktree click switches the current tab. Delay that switch
  through the double-click interval so opening a neighbor preserves the original view.
- File Browser shares the File Tree and preview, starting at HEAD without the graph or sidebar.
  Single-click toggles a folder in place. Double-click and Open folder change the root.
  On refresh, keep the selected History tab and resolve the revision against the new snapshot
  or reloaded history page. File Browser follows HEAD. Discard expired path handles and rebuild
  open folders and previews using handles from fresh listings. Never send a display label as a path.
- Use the app's context menus for actions on groups, refs, files and commits. Identify the
  source and destination for merge and rebase. Distinguish local and remote deletion.
  Stage and Unstage apply immediately after validation. Confirm Discard and Delete separately
  and list the paths at risk. Folder actions always review the matching status rows.
  Send user-requested file and checkout removals to desktop Trash. A failed move stops the
  command. Keep nested repositories out of bulk file actions and review them individually.
  Keep successful command details under More → Last Git result. Show failures in a dialog
  and put transient refresh warnings in the toolbar tooltip.
- Put source and destination side by side in transport dialogs, stacking them on narrow
  windows. Keep force and deletion under Advanced. Reset the lease on target changes.
- Group workspace terminals by listed worktree and resolve actions against the row's checkout.
  Worktree selection only changes the view. Show why removal is unavailable on protected rows.

## Operational limits

- Use the installed Git on supervised workers. Terminal context discovery has its own queue
  and permissions. The server can watch eight checkouts with up to 64 directories per listener.
  The visible, focused tab checks about every five seconds to catch missed changes. See
  [snapshot lifetime and refresh](../user/workspaces.md#find-your-way-around).
- Keep unsent commit and conflict drafts in the window. Moving to another window or losing
  the process can lose edits. Never include drafts in workspace updates, diagnostics or layouts.
- Interactive rebase accepts up to 64 commits and 8 KiB per message. The worker validates
  a first-parent range and builds the instructions itself. Only supported two-parent merges
  can be replayed. Reject an unsupported topology before starting.
- Reset, split and interactive rebase retain the old commit under `refs/witty/recovery/`.
  These refs keep objects reachable and have no automatic expiry. They cannot restore unstaged
  files or the index. See [recovery](../user/workspaces.md#rewrite-and-recover-history).
- Patch exchange is bounded at 512 KiB. ZIP export holds up to 15 MiB in the server's operation
  budget. Keep the [image input and decoded preview limits](../user/workspaces.md#repository-settings-and-local-tools)
  separate so a small compressed file cannot force an unbounded allocation.
- GitHub (`gh`) and GitLab (`glab`) hosting runs on a separate bounded worker pool (two workers,
  eight slots, one pending request per window) and never executes during local Git snapshots or
  in the background ([ADR 0065](../adr/0065-cli-backed-git-hosting.md)). Hosted repository
  deletion requires a server-issued one-use review and exact typed `<host>/<owner>/<repo>`
  confirmation; removing a local remote never touches the host.

## Checks for changes to Git tabs

Use disposable repositories, isolated Git configuration and local remotes. Test the user action
and inspect the resulting index, working files, refs or remote tip independently with Git.

| Change | What to verify |
| --- | --- |
| Tab lifetime and input | Move a tab, close the last shell, detach and restore. Check that a Git-only workspace stays usable and typing never reaches a hidden terminal. |
| Trust and navigation | Start with [two linked checkouts](../user/agents-in-worktrees.md). Check distinct indexes, shared approval, revocation and replacement. Verify that switching the Git view leaves both shell directories and HEADs alone. |
| History and diffs | Cross a page boundary and move a ref externally. Check both merge parents, rename history and line mapping. Show partial results at the [review limits](../user/workspaces.md#review-limits). |
| Staging and commits | Test partial edits, CRLF, missing final newlines, unusual path bytes, stale selections and failed hooks. A failed line action must never widen to a file. |
| Writes and recovery | Race an external edit, a moved stash and a changed remote lease. Reattach during a conflict and compare the recovered tree after a rewrite. Cancellation can leave partial changes. Never replay a write on reconnect. |
| Presentation | Check both tab styles, narrow windows, keyboard focus, light and dark themes, long paths and mixed selections. Keep actionable labels available without relying on color. |
| Hosting | Test simulated `gh` and `glab` providers across two hosts (plus two accounts on one GitHub host): verify zero cross-host token leakage, pagination, rate limits, `401` expiry/revocation, offline local Git continuity, typed `<host>/<owner>/<repo>` delete guard, PR/MR branch and worktree checkout, and GitHub notifications. |
