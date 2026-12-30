# Agents in worktrees

Give each Claude Code session a separate checkout so two agents can edit the same file on different branches.

## Make two worktrees

Start in a repository with at least one commit. Here the example repository is `~/harbor`.

```sh
cd ~/harbor
git worktree add -b docs/api-guide ../harbor-api-guide
git worktree add -b feat/rate-limits ../harbor-rate-limits
```

You can also create each checkout and start an agent from Witty.

1. Choose **File → Git Client**. Right-click **Worktrees** and choose **New worktree…**.
2. Under **Based on**, select the local branch to start from. Enter a new name such as
   `docs/api-guide` and an unused folder such as `~/harbor-api-guide`. To check out an
   available local branch unchanged, leave the new name blank.
3. Under **After creation**, choose your agent profile. If its normal folder differs, confirm
   **Use … for this launch only**. Your saved profile keeps its usual folder.
4. Choose **Review worktree**, check the base commit, branch, destination and profile, then
   choose **Create**. Keep the Git tab open while Witty verifies the new checkout.

If the agent fails to start, the checkout is still available. In the original Git tab, open
**More → Last Git result…** and choose **Retry** followed by the profile name. Witty checks
the branch, commit, folder and profile again. Retry never creates another worktree.
If you selected **Create only**, start an agent manually as described below.

## Start one agent per tab

Press [Ctrl+Shift+T](keyboard.md#default-shortcuts) to open a tab for the API guide. Run these commands there.

```sh
cd ~/harbor-api-guide
claude
```

Press **Ctrl+Shift+T** again. In this new tab, start the second agent.

```sh
cd ~/harbor-rate-limits
claude
```

Hover over each tab title to [check the branch](workspaces.md#branch-label-and-repo-marker) before giving each
agent its task. You should see `docs/api-guide` and `feat/rate-limits`. Both tabs share a workspace and
the same coloured marker because the [worktrees belong to one repository](workspaces.md#how-repositories-and-worktrees-are-recognised).

Run `claude` directly. Without shell integration, Witty's [close check](workspaces.md#known-limits)
misses `exec claude`. Witty can't [detect Claude Code by process](agents.md#claude-code) inside tmux,
though tmux can pass status reports through.

### Start from a Git tab

Choose **New Terminal Here** on the worktree you want. Check the folder with `pwd` before
starting your agent. If the agent fails to start, the worktree is still there. Use that
same checkout when you retry.

If you use **New Tab** with a profile instead, check its [starting folder](settings.md#profiles).
A fixed folder takes precedence. With the default folder, a configured workspace directory
also takes precedence over the Git tab’s checkout. See [Git tabs](workspaces.md#git-tabs).

## Review the changes

Select the first tab and choose **File → Git Client**. Check that the [Git tab](workspaces.md#git-tabs) points
to `~/harbor-api-guide` before trusting it. Pick an unstaged file under **Working Copy**, then pick a
commit in **History**. **Go to Terminal** takes you back to the same agent.

If the agent keeps committing while you read, the active History tab updates automatically.
A refresh can return you to the first page of commits. To review just the agent's
branch changes, mark the base branch for comparison, right-click the agent's branch and choose
**Compare from merge base**. **Files** opens the changed paths. Use **Tree** and **Blame** to
[trace a line through a rename](workspaces.md#trace-a-line), then **Back** to retrace your steps.

Return to that Git tab and click `harbor-rate-limits` under **Worktrees** to review the second agent's
changes in place. Double-click a worktree to open it in the next tab. Neither action moves an agent
or checks out a branch. The **Terminals** list uses the names on the terminal tabs.

## Find the agent that needs you

Press **Ctrl+Shift+O** for the [Overview](notifications-and-tray.md#the-overview).
**Activity** puts **Needs you** first. Choose **Workspaces** to see a heading for
each worktree in this workspace. The Overview badge counts terminals that need you across all
workspaces, even detached ones. Muted terminals don't count.

By default, Witty sends a [notification](notifications-and-tray.md#notifications)
if an agent needs you while no Witty window has focus. Click it to return to the right tab.
The [tray icon](notifications-and-tray.md#the-tray) also shows how many
terminals need you. On GNOME, install the
[AppIndicator and KStatusNotifierItem Support extension](notifications-and-tray.md#what-to-install) for the icon.

## Give each repository a workspace

To [group new tabs by repository](workspaces.md#auto-workspace-per-repo), set this in
[`~/.config/witty/config.toml`](workspaces.md#settings). If you already have a `[workspaces]` section,
add or update the setting there.

```toml
[workspaces]
auto_per_repo = true
```

This setting leaves existing tabs in place. New tabs that start in either worktree share the
`harbor` workspace.
In the same section, [`window_mode`](workspaces.md#window-modes) defaults to `"switcher"` (Freeform).
Use `"single"` to share one window or `"window"` to give each workspace its own window.
