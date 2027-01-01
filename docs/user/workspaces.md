# Workspaces and git context

Witty knows which git repository, worktree and branch each terminal is in. Tabs show the branch and a colour per
repository. Workspaces group tabs: you can create, rename, switch and end them, and move tabs and panes between them.
The [Workspace Manager](#workspace-manager) keeps a list of folders you can open from any window.
With auto workspace per repo on, new terminal tabs go to their repository's workspace. [Git tabs](#git-tabs) open beside the current tab.

## Settings

In `~/.config/witty/config.toml`:

```toml
new_terminal = "tab"        # "tab" (default) or "window"

[workspaces]
window_mode = "switcher"    # Freeform (default), "single" or "window"
hide_single_switcher = false
auto_per_repo = false       # true or false (default)
```

- **`new_terminal`.** With `"window"`, New Tab (its shortcut, the tab bar's **+** button, the menu) and every New
  Tab with a profile (the menu, the tab bar's **▾** list) open a new window running that profile in the focused
  terminal's folder. Splits, New Window and reopening a session are unchanged.
- **`hide_single_switcher`** hides the switcher when this window has just one workspace.
- **`window_mode`.** How a window shows workspaces; see [Window modes](#window-modes).
- **`auto_per_repo`.** Auto workspace per repo; see [Auto workspace per repo](#auto-workspace-per-repo).

You can also change these options in Settings. Witty reloads the file as you save it, and a change
applies to every open window. An unknown value or key is an error, like every other setting.

## The workspace switcher

The button at the start of the tab bar shows this window's workspace. Its list holds:

- **Every workspace.** An amber dot before a name means a terminal there needs you, the same
  [Needs you](agents.md#status-markers) the tabs show. Rest the mouse on the row to see how many. The workspace's
  scratch terminal counts. Muted terminals don't.
- **Workspace Manager…**, **Git Client** and **File Browser**. The last two open in this window's workspace.
- **New Workspace…**, **Move Workspace to New Window** when the window holds more than one, and **End Workspace…**.

## The tab bar

- In **Scroll** style, click the left or right arrow to see more tabs without changing the active tab. Each arrow
  appears only when there are more tabs in that direction. Hold a dragged tab over an arrow to keep scrolling, then
  release it where you want to move it. The down arrow before **+ New** lists all tabs in the workspace in order.
- In **Wrap** style, tabs can shrink by up to 15% if that keeps them all on one row. Otherwise each row that wraps
  fills the available width. Tabs with clipped text get extra space first. The last row keeps its usual widths.
- **The New button** has two halves. **+** (**+ New** in the Scroll tab
  style) opens a tab with the default profile. **▾** lists the profiles, then New Window, Git Client, File Browser, Split Right and Split Down.
  The splits act on the focused terminal; with no focused terminal they are disabled. With the Scroll tab style the
  tabs scroll and the button stays put at their right; with Wrap (the default) it follows the last tab, on the bottom
  row.

## Splits

Use **Alt+Left**, **Alt+Right**, **Alt+Up** or **Alt+Down** to focus a neighboring pane. When two
panes share an edge with the one you are leaving, Witty picks the longer shared edge. A tie goes
to the first pane in reading order. Focus stops at the edge of the tab.

A split (Split Right, Split Down, their shortcuts) opens a shell in the same place: in the focused terminal's folder.

- When the focused terminal was started from a profile that runs a shell (no `command`, no `agent`), the split
  starts that profile again, with its environment.
- Otherwise (a profile with a command, such as `ssh` or `htop`, an agent profile such as Claude Code here, or no
  profile) the split starts the default profile. A split never starts a second agent: if the default profile hosts
  an agent, the split starts your shell.
- A profile's `split` setting overrides this: `"duplicate"` starts the profile again (an `ssh` profile then connects
  again), `"default"` starts the default profile. See [settings](settings.md#profiles).
- **Split with Profile** (in the Pane menu, a pane's right-click menu and the command palette) splits the focused
  terminal to the right with the profile you pick, started as its own `cwd` says.
- **Closing a tab.** Every tab shows a **×** at its right end, always; it lights up under the pointer. Click it to
  close the tab.
  Middle-clicking a tab also closes it. Either way, Witty asks first if a program is running in the tab (see
  [what counts as running](#known-limits)).

## Windows and the scratch terminal

- **The title.** A window's title is the name of the workspace it shows, then `| Witty` (`brave-otter | Witty`). It
  follows a rename or a switch to another workspace.
- **Drag a tab out** of the window and let go outside any Witty window: the tab opens in a new window of its own.
- **Drop a tab on another Witty window** and it moves there, where you drop it in the tab bar, or at the end.
- **A window's only tab** stays where it is when you let go outside every Witty window. Dropped on another window, it
  moves there and its old workspace ends, with its scratch terminal; the old window then does what [a window whose
  workspace ends](#closing-and-opening-windows) does. If the scratch terminal is running a program, Witty keeps the
  tab and says so; close the scratch terminal or promote it to a tab first.
- **The scratch terminal** (**F12**, `toggle_scratch`) drops down over the current tab, below the tab bar, at 40% of
  the height. Drag its bottom edge to resize it (15% to 90%); Witty remembers the height for next time. Hiding it
  (F12 again, or **Hide** in its right-click menu) keeps it running. **Promote to Tab** in its right-click menu, or
  **Workspace → Promote Scratch to Tab**, turns it into a normal tab. It belongs to the workspace: it goes with the
  workspace to another window, and ends when the workspace ends.

## Closing and opening windows

- **Closing a window detaches its workspaces.** Their terminals keep running in the Witty server. Each workspace stays
  in the switcher and the [Overview](notifications-and-tray.md#the-overview), ready to open again.
- **When a window's workspace ends** (its last tab closes or exits, you end it, or its only
  tab is dropped on another window), a window in window mode closes. In Freeform and Single window modes it returns to the last workspace used in that window.
  If there is none, it opens the most recently detached workspace or closes when none is available.
- **Running `witty`** opens the workspace you detached most recently, or a new workspace when none is detached. (In
  [single window mode](#window-modes) it raises the window you used last instead.) When other workspaces are still
  detached, a notice at the bottom says so, for example "Reattached brave-otter (2 more detached)"; find them in the
  switcher or the Overview.
- **A terminal ends only** when its program exits, when you close it, when you end its workspace, with **File →
  Quit and End Everything**, or when the Witty server stops (see [After a crash, a reboot or an
  upgrade](#after-a-crash-a-reboot-or-an-upgrade)). Closing it, ending its workspace and Quit and End Everything put
  its session in Recently Closed. A new tab whose shell cannot start is never listed, but one whose
  profile's command is missing is: the command runs through a shell, so its failure is an exit. An entry you reopen that
  cannot start, because its folder is missing for example, stays in Recently Closed, unchanged. So does one whose
  profile's command fails within 2 seconds of starting.

## After a crash, a reboot or an upgrade

Witty saves the layout of every workspace as it changes: its tabs, their splits and sizes, and for each terminal its
folder, title and profile, and the command or agent it was running. It never saves what a terminal showed or its
scrollback.

- **When the server crashes on Linux, running programs keep running,** as long as the `witty-keeper` process that
  starts the server is installed and still alive. Witty restarts the server at once (at most 3 times in 10 minutes;
  after that the next `witty` starts one), and each program returns to its terminal's place in the saved layout with a
  blank screen, which a full-screen program redraws. A terminal the saved layout does not name appears in a detached
  workspace called "Recovered". Without the keeper, a crash ends every program.
- **When there is no keeper on Linux, Witty says so:** "Crash protection is off: programs end if the Witty
  server crashes." The windows open at that moment show it once, or the next one you open when there is none. It stays
  as the first row of the [Overview](notifications-and-tray.md#the-overview) for as long as it is true. The second line
  tells the two cases apart:
  - "Restarting Witty turns it back on but ends them." `witty-keeper` stopped while Witty ran. To restart when it suits
    you, stop the server with `pkill -x witty-server`, then open Witty. This ends every running program; the
    workspaces come back detached, with a fresh shell in each terminal's folder. Don't use **Quit and End Everything**
    for this: it clears the workspaces.
  - "Witty started without witty-keeper; server.log says why." Look in `~/.local/state/witty/server.log` for the line
    "started without the keeper" or "running without the keeper". It is written once, as the server starts: if
    the log has grown large since, look in `server.log.1` beside it. Put right what the line names (install
    `witty-keeper`, for example), then restart Witty the same way.
- **Shell integration marks stop working in a terminal taken over after a crash,** until its shell restarts: the
  terminal keeps running, but Witty refuses its marks, so its command questions and agent session are not tracked.
- **When a newer Witty takes over with Upgrade… on Linux,** running programs keep running and keep their screens,
  and every window reopens where it was: see [Upgrading to a new build](#upgrading-to-a-new-build).
- **When the server stops any other way** (you logged out or rebooted, a newer Witty restarted it with **Restart Now…**,
  or it crashed with no keeper), the next server brings every workspace back **detached**, with a fresh shell in each
  terminal's folder. They wait in the switcher and the [Overview](notifications-and-tray.md#the-overview) like any
  detached workspace, and running `witty` opens the one you used last. Terminals whose folder is missing (a network
  drive not mounted yet at login, say), or whose shell cannot start, leave their workspaces and wait in Recently Closed
  instead, each with its folder, command and agent session (the newest 50 entries are kept); reopen them once the drive
  is back. The first window you open says how many went there.
- **Nothing runs again on its own.** A terminal that was running a command, or an agent, comes back as a shell holding
  a command. For a known Claude Code or [Codex](agents.md#codex) session, Witty offers `claude --resume=…` or
  `/usr/bin/env TERM_PROGRAM=witty+kitty codex resume …`. Otherwise it offers the command its shell was running or the one it was started with. When a window shows the terminal and no program
  is running in it, Witty asks "Run this again in *tab*?" with the whole command: **Run** types it at the prompt,
  **Don't Run** forgets it, and **Cancel** leaves it held without asking again in that window. The question takes no
  answer for its first half second, so typing meant for the terminal never answers it. If you started a program in
  the terminal meanwhile, Run keeps the command, Witty says so, and asks again once the program ends. A held command is
  kept until you answer, even across another restart.
- **Quit and End Everything clears the saved layouts:** the next `witty` opens one new tab. Closing a window or
  detaching keeps them.
- **A stopped server records nothing in Recently Closed;** its terminals come back in their workspaces instead.
  Saving happens at most once a second, so a crash can lose the last second of changes.
- The layouts live in `~/.local/state/witty/layouts.json` (`$XDG_STATE_HOME/witty`), readable only by you. A damaged
  file is moved aside as `layouts.json.corrupt-…` and nothing is restored from it. One Witty could not open (wrong
  permissions, say) stays until Witty next saves, which keeps it as `layouts.json.unread-…`. If you go back to an
  older Witty, it leaves the newer one's file as it is, restores nothing from it and keeps its own layouts beside it, in
  `layouts.v4.json`. The newer Witty then opens whichever was saved last, and keeps its own earlier file as
  `layouts.superseded.json`.

## Upgrading to a new build

After you install a new build ([Installing](install.md)), the Witty server that is running is still the old build.
The first window of the new build you open meets it and says the running server is older than this window. On Linux
the banner then offers:

- **Upgrade…**, when the old server can hand its terminals over: it was started by `witty-keeper`, its build has
  Upgrade… too, and it holds its hook socket and its state lock. While the window asks the keeper which of the two
  to offer, the banner shows only **Later**.
- **Restart Now…** otherwise (a build from before the keeper, a server started without it, or one without its hook
  socket or its state lock). It ends every
  terminal, and the next server brings the workspaces back with fresh shells (see [After a crash, a reboot or an
  upgrade](#after-a-crash-a-reboot-or-an-upgrade)).
- **Later**, beside either: this window closes; the old server and your other windows keep working.

### What Upgrade… does

Witty asks first: "Upgrade the running Witty to this version? Every terminal keeps running, and every open window
reopens as this version." Then:

- This window's banner says "Upgrading Witty to this version: the running server hands its terminals over…".
- Every window of the old build is covered by "Upgrading Witty…" and "This window reopens as the new version. Its
  terminals keep running." Typing, clicks and commands do nothing there meanwhile; a dialog open in it closes
  unanswered, and Witty asks again later where it still needs an answer. Keys typed in the moment before the overlay
  appears wait: if the upgrade stops, they reach the terminal then, once and in order; if it finishes, they are
  dropped, as the window reopens.
- The new build's server takes every terminal over. Each program keeps running, and each terminal keeps its screen,
  its scrollback and its modes: a full-screen program stays on its alternate screen, with its mouse and paste modes.
  What a program writes during the upgrade appears afterwards, once, with nothing lost.
- As after a crash, shell integration marks stop working in each terminal taken over, until its shell restarts: its
  command questions and agent session are no longer tracked.
- Each old window then reopens as the new build on the workspace it showed, with the same tab and pane focused. A
  window that showed only the Overview reopens on the Overview, and the window where you chose Upgrade… opens what it
  was opened for, once the other windows are back (it waits at most 30 seconds for them, then shows the Overview
  instead if it was opened for nothing in particular). A window opened while the upgrade ran reopens too, on the
  workspace it asked for, else on the Overview.
  Sizes and positions are not kept (see [Known limits](#known-limits)).
- **The clipboard comes along:** text a window copied is put back on the clipboard when it reopens, as long as it was
  still on the clipboard and is at most 1 MiB. The primary selection (select to copy, middle-click to paste) is not
  carried; select the text again.

### When the upgrade can't bring everything

Upgrade… falls back a step at a time rather than failing:

- **The layout can't be read** (the old build saved it in a newer format than this build reads, or it is damaged):
  every terminal still comes across with its screen, as a tab of a detached workspace named "Recovered". One old
  window reopens on the Overview, the one you used last, and the other old windows close.
- **The two builds can't pass screens** (they hand over in different formats): the workspaces come back from the
  layout the old server saved as the upgrade began, and every program keeps running on a blank screen; a full-screen
  program is asked to redraw. Without a readable layout, the terminals go to "Recovered".
- **Nothing could move:** the old server keeps running everything, and no terminal or program is lost.
  - This window says "The new build couldn't take over: *why*. The old build keeps running its terminals." and offers
    **End Old Terminals…** and **Keep Old Build**. End Old Terminals… asks first, listing the old build's terminals,
    then stops the old server, which ends them all, and starts this version's, as Restart Now… does. Keep Old Build
    closes this window.
  - Each old window shows "The upgrade to the new build did not finish (*why*). This window and its terminals stay
    with the build they run on. Closing this window ends its terminals, and New Window is off." For as long as that
    window is open, closing it, or any of its tabs or panes, always asks first with the list of what ends; New Window,
    switching workspace, moving a tab or pane to another workspace or window, and dragging a tab out are off and say
    so. Its terminals never run unseen: end them, or open a window of the new build and try Upgrade… again.
  - A program that hasn't read what was typed or pasted into it (it is busy, and more waits than its terminal holds)
    ends here too, saying so, rather than have that input cut off. Try again once the program has read it.
  - A session reopened with **Reopen and Run** whose command is not typed yet (its shell has not shown its prompt)
    ends here too, before any window is covered: "terminal *N* has a command still to type; try again in a moment".
    The command would be lost otherwise. Try again a few seconds later.
  - So does an agent for which [messages](agents.md#turning-messages-on-and-off) are being turned on or off: "Witty is
    changing the configuration of an agent for messages; try again in a moment".
- **Another upgrade is running** (two new windows chose Upgrade…): the second says "Another window is upgrading Witty
  now. Try again once it has finished." with **Try Again** and **Later**.
- **An old window hears nothing for 30 seconds:** it leaves the overlay and says "The upgrade did not finish in time.
  This window serves on with the build it runs on."
- **A window can't reopen as the new build:** it says "Could not reopen this window as the new version: *why*. Its
  terminals run on in the new version; launching Witty shows them."
- **The new server fails after the old one let go** (rare): Witty restarts a server as after a crash, the old
  build's or the new one's, and gives it the terminals. Every program keeps running, on a blank screen, in the
  workspaces saved as the upgrade began. If it is the old build's, the reopened windows, now the new build, offer
  Upgrade… again, so you can try again.

## Git tabs

To review a terminal's worktree, press **Ctrl+Shift+G** or choose **File → Git Client**,
**▾ → Git Client**, or **Git Client** in the command palette or a terminal's right-click menu. In the
Overview, right-click a worktree in the current workspace. In a split, the focused pane supplies the folder.
If there's no local Git context, choose a known worktree or enter a repository path under
**Open Folder**. You can use `~` for your home directory, as in `~/projects/api`. Witty expands it
before asking you to trust a repository. **Copy Path** copies the absolute path.

Press **Ctrl+Shift+B** or choose **File Browser** from the File or **▾** menu to browse committed files at HEAD in a separate tab.
The tree and preview fill the tab. For a different revision, select a commit in **History** and choose **File Tree**.

In either view, click a folder to expand or collapse it in place. Double-click it or right-click and choose
**Open folder** to make it the root of the tree. Choose **Up** to return to its parent. Click a file to preview it.

The three buttons at the bottom of the tree work independently. **Ignore case** sorts uppercase and
lowercase names together. **Folders first** keeps folders above files. **Reverse order** sorts from Z to A
within each group. Witty remembers these choices across launches and shares them between File Browser
and File Tree.

With a Git tab active, **New Tab** starts a terminal in the [workspace directory](#choosing-a-directory).
If you left that blank, Witty uses the Git tab’s worktree once it has verified the checkout.
A profile with a fixed starting folder still uses that folder.

### Repository trust

Check the path before choosing **Trust and Open**. Git can run configured programs such as filters
even when reading changes. Witty remembers your approval on this computer across tabs, workspaces
and restarts. Linked worktrees of the same repository share that approval, including worktrees you
create later. Other clones and submodules have their own approval. Opening an approved repository
can contact its remotes and prune stale tracking branches [according to your fetch settings](#clone-fetch-pull-and-push).

Witty verifies the checkout and shared Git directory before reopening them. If a different repository
replaces the one at that path, check the target again. Use **More → Forget Repository** to remove
approval for the repository and all its worktrees. The picker lists up to 16 recent approvals.
Older approvals still work.

The layout stores the folder and page. Approval lives separately in the server's private
`git-trust.json` file. Opening a Git tab starts no shell.

### Find your way around

The sidebar starts with **Working Copy**, **History**, **Terminals** and **Hosting**. Drag its right edge to resize it.
Witty remembers the width for all Git tabs in that workspace, even after a restart. If the window
is too narrow, the sidebar shrinks until there’s room for your preferred width again.
Use **Filter repository** to find a worktree, branch, remote, tag, stash or submodule. Expand folders
to see names that share a prefix. A checkmark identifies the current branch.

The right panel shows the branch, upstream and ahead and behind counts. Hover over the branch
to see the repository path. Use the circular arrow to refresh or the three dots for **More**. This menu
includes **Hide Navigation** and **Show Navigation**. In a narrow window, the lists open inside **More**.

- **Working Copy** opens first when there are changes. Select a file under **Unstaged** to see the difference
  between the index and the working tree, or under **Staged** to compare HEAD with the index. A file
  can appear in both panes. Conflicted files have a red **U** in **Unstaged**. The branch line can also show a merge
  in progress or a paused rebase, cherry-pick or revert. **Copy** copies the returned preview.
- **History** opens first on a clean checkout or a bare repository. The graph stays above three tabs.
  **Commit** shows the author, committer, message and file summary. Click the full ID to copy it,
  select a parent to visit it or use **Full patch** to see the original preview. Large or incomplete
  previews open directly as patches. **Changes** lists changed files and **File Tree** browses the
  entire revision. Select a path for a preview. Selecting another graph row keeps the same tab.
  A merge starts with the first parent. Use **Parents** to choose another.
  [Compare commits](#compare-commits) or [trace a line](#trace-a-line) without checking them out.
- Under **Worktrees**, click a checkout to switch this tab to it. Double-click or right-click and choose
  **Open in Next Tab** to keep the current view and open a new one beside it. Neither action checks out
  a branch or moves a shell. If the checkout is missing, use **Back to Previous Worktree**.
- Select a branch under **Branches** or **Remotes**, a commit tag under **Tags**, or an entry under
  **Stashes** to inspect its commit in History. Even a tip outside the displayed page has a preview.
  Right-click and choose **History from here** to limit the graph to that tip and its ancestors.
  **Submodules** lists folders from the indexed `.gitmodules`. Select one to open the local checkout.
- **Terminals** groups terminals in this workspace by worktree, with the viewed checkout first.
  Split panes have separate rows with pane numbers. When a pane's directory is unavailable,
  **New Terminal Here** uses that pane's worktree root.
  Choose a row to focus that terminal, or **New Terminal Here** to start another. **Go to Terminal**
  returns to the original terminal while it still matches.
- **Hosting** connects the tab's matched GitHub or GitLab remote to pull/merge requests, issues,
  and GitHub notifications without polling in the background. See [GitHub and GitLab hosting](#github-and-gitlab-hosting).
- Opening the same folder again brings its existing Git tab forward. Use **More → Open in Another Tab**
  to compare two selections independently. Drag pane borders to resize. In a narrow window, use
  **Show list** and **Show diff** to move between a list and its preview.

When you switch tabs in the same workspace, Witty keeps the most recently hidden Git view and
diff for up to three minutes per window. While hidden, the tab listens for file changes without
polling local status. Automatic fetch can still run while the tab is hidden. When you return, Witty shows the saved view immediately and refreshes it in the
background if a check is due. Closing the tab, switching worktrees or leaving the workspace
clears the saved view immediately.

**Refresh** reads local data, including upstream counts based on refs you already have. The active tab
checks about every five seconds while visible and focused. Returning to the tab or window runs a
check if one is due. File and ref changes in watched directories can bring that check forward,
including edits made while the tab was hidden. Witty pauses automatic refresh while you
select lines, use a menu or review an action. Working Copy updates its file list.
History and File Browser refresh automatically when a branch, tag or HEAD changes. Witty
groups changes into at most one automatic check per second. If more changes arrive during a
refresh, Witty checks again after the limit expires. A failed local read retries while the tab is focused.
Hover over **!** to see a refresh warning or click it to retry.

After a successful command, choose **More (⋯) → Last Git result** to read its message and any
details. Command failures appear in a dialog. A newly created worktree offers **Open in Next Tab**
and **New Terminal Here**. You can also [start a profile as part of creation](agents-in-worktrees.md#make-two-worktrees).
Choose **Create only** to leave the new checkout idle. When starting a profile, the new checkout
takes precedence over the workspace folder. A profile with a different fixed folder requires
confirmation for that launch. Use **Retry** in the result to request another launch in the same checkout.

A workspace can have up to 128 Git tabs. Its Git tabs stay open when its last shell exits. Closing a Git
tab adds nothing to Recently Closed. Closing the last tab still checks a running scratch terminal.

### Stage and commit

1. In **Working Copy**, scroll the two file panes independently or drag the divider between them.
   Click a folder to fold it. Use **List** to see full paths or **Tree** to restore folders.
   **Filter files** searches both panes. Select a file to review its diff. Double-click to stage
   or unstage that file, or right-click for file actions such as copying its relative or full path.
   In narrow previews use **File actions** for whole-file commands.

   To select several files in one pane, Ctrl-click individual files (Command-click on macOS)
   or Shift-click the end of a range. Ctrl+A (Command+A on macOS) selects all eligible files
   in the focused list, including those off screen. Filtering or folding removes hidden files
   from the selection. Click **Stage (3)** or **Unstage (3)** for a selection of three files,
   or press Enter in the focused list. Right-click a selected file to copy all selected paths.
   Click a single file or press Escape to leave multi-select. With a file focused, Ctrl+C
   copies relative paths and Ctrl+Shift+C copies full paths. Ctrl+Shift+Alt+O opens one file.
   Ctrl+Shift+Alt+S stages or unstages the entire focused pane. Use Command for Ctrl on macOS.

   Right-click a file and choose **Show in file manager** to open its folder. **Ignore** in
   **Unstaged** proposes rules for the exact paths, containing folders or file extensions.
   Review and edit the root `.gitignore` before saving. Tracked files stay tracked.

   Right-click a folder to review staging, unstaging, discarding tracked edits or deleting
   untracked files in that folder. Check the list before confirming. Witty moves the folder to Trash as one
   item if it contains only the reviewed files and their parent folders. Otherwise it moves
   the listed files individually and removes newly empty folders up to the selected folder.
   Ignored files and nested repositories stay in place.

   Git shows a standalone nested repository as a single untracked row ending in `/`.
   Right-click that row and choose **Move repository to Trash**. Review the path before
   confirming. This moves the entire folder, including its `.git` history, local changes
   and ignored files. Restore it from your desktop Trash to undo the move. Linked worktrees
   and submodules have separate management commands.

   Witty uses `gio trash` or `trash-put` for these moves. If Trash is unavailable or the
   filesystem refuses the move, Witty stops and shows the error. In a batch, earlier files
   may already be in Trash.

   **Stash 2 files** saves both staged and unstaged changes to the two selected files.
   It also removes any selected untracked files from disk after saving them in the stash.
   Other staged changes stay in place. For staged deletions or renames, select every tracked
   change and either all or none of the untracked files.

   **Save as patch** exports the selected changes from that pane. The unstaged selection
   can include untracked files. Enter a new absolute file name and review the patch before
   saving. Both export and import support binary changes up to 512 KiB.

   **Stage all** and **Unstage all** include files hidden by filters and folded folders.
   They require a complete list. Right-click a pane heading for these commands during
   multi-select or for **Choose files**. The number on **Commit** counts staged files.
2. Hover over a hunk or select one of its lines to reveal actions on the hunk header.
   Right-click a green added line or a red removed line and choose **Stage line**.
   For a range, drag or Shift-click, then right-click inside it and choose **Stage selected lines**.
   This stages only changes in the selection. In **Split**, it applies to one side.
   In **Staged**, the same commands unstage lines.
   To combine separate changes, check lines in the gutter or press Space on a selection,
   then use the toolbar. For a replacement, include both the removed and added lines.
   If the diff is incomplete, try **Show more**. Witty stops if it cannot apply just your selection.
3. Enter the summary and description below the diff. Choose **Commit**, then **Review commit**.
   To save unfinished work instead, choose **Stash** beside **Commit**.
   **Recent messages** and **Load template** can fill in the message. You can change the author
   for this commit, add a sign-off or request a signed commit. **Amend** replaces the tip.
   Check its ID and the preview before confirming.
4. After a failed hook, check **Details** and the refreshed file lists. **Commit**
   returns to the message. **Keep draft and close** also leaves it available when you come back
   to this tab and worktree in the same window.

**Stage** and **Unstage** apply immediately to files, hunks and selected lines.
To discard changes, select files in **Unstaged** and right-click the selection.
**Discard** restores tracked files from the index, keeping any staged changes.
**Delete** moves untracked files to desktop Trash. Each command asks for confirmation and
lists the affected paths. If you select both kinds, choose which group to review from the
menu. With just one kind selected, the Delete key opens the corresponding confirmation.

### Manage branches, stashes and worktrees

Right-click a sidebar heading to create or manage entries, even when the list is empty.
For example, right-click **Worktrees** and choose **New worktree**. Right-click a branch to
start a worktree there, or right-click a commit to create a branch or tag at that revision.
These actions use the row you clicked, even if the diff shows another commit.

In **History**, right-click a commit to see each local branch, remote branch and tag pointing
to it at the top of the menu. Open a name to pin it in **Refs**, filter history from its tip,
inspect the commit or copy the name. In a tag menu, **Show tag details** displays the annotation
or identifies a lightweight tag.

On an inactive branch, **Checkout as worktree** opens the new worktree form.
**Fast-forward to** uses the displayed remote-tracking branch. Fetch first to update that tip.
Review both names and commit IDs before confirming. The current checkout stays in place.
Witty refuses to move a branch in use by another worktree or one with divergent history.

- **Branches** shows where a branch is checked out. You can switch, create, rename, set an
  upstream, track a remote branch or check out a commit with a detached HEAD. If local changes
  block a switch, commit or stash them and try again. Tags can be lightweight, annotated or signed.
- **Protect branch** saves a local Witty preference in the repository. It blocks renaming, deleting,
  amending or rebasing that branch in Witty, and force pushes or remote deletions for that branch
  name. Commands run in a terminal and other Git clients have their own rules.
- **Stash changes** lets you name a stash and include untracked files. Inspect a stash before
  applying, popping, branching from it or dropping it. Worktrees share the list. If the selected
  stash has moved, refresh and select it again. A conflicting pop keeps the stash.
- **Worktrees** lets you create, lock, unlock, move and remove checkouts. Open the result beside
  the current tab or start a terminal there. Before moving or removing one, move terminals and
  agents out of it and close or switch Git tabs using it. **Preview prune** shows stale worktree
  records that Git would remove. To remove the checkout you are viewing, right-click it,
  choose **Switch to main worktree**, then right-click the original checkout and choose
  **Remove worktree**. Witty moves the checkout folder to Trash and asks Git to remove its
  registration. Restoring the folder recovers the files. Recreate the worktree through Git
  to restore the registration. Keep a branch or tag pointing to detached commits you want to save.

### Integrate and resolve conflicts

Right-click the source branch or commit to merge into your current branch or rebase the
current branch onto that revision. Right-click a commit to cherry-pick or revert it. **More
actions** includes fast-forward, squash merge and sequences of up to 64 commits. Review the
execution order before confirming. A squash leaves changes for you to commit.
If Git stopped during an operation, even one started in a terminal, return to its worktree to
see the available actions.

1. Select a conflicted file and choose **Resolve**. Read the labels above the base and both sides.
   During a rebase the incoming change comes from the commit being replayed.
2. For text, accept the current side, incoming side or both per block, or edit **Working result**
   directly. You can use a configured **External merge tool** for eligible text files. For a
   deletion, binary file, link or submodule, review the available whole-file or pointer choices.
3. **Save result** writes the working file. Choose **Review saved result** and check the file again
   before **Mark resolved** stages it. If a tool or agent changed the file or index, reload and
   compare before applying your edits. The editable text limit is 512 KiB.
4. Repeat for each remaining path. Use **Continue** when offered. **Skip** omits the current
   change. Review **Abort** carefully, as it can discard work done during the operation.

### Clone, fetch, pull and push

From the Git picker choose **Init** or **Clone** and enter the absolute path of a new directory
under an existing parent. Open the result with **Open in Next Tab**. After an interrupted clone,
inspect the destination before starting again.

Right-click **Remotes** and choose **Manage remotes** to add, change or remove a remote. Enter
an absolute local path or a Git transport address such as `git@host:team/project.git` or
`https://host/team/project.git`. Keep credentials out of the address.

- **Fetch** updates local tracking branches. The default is to fetch when you open an approved
  repository and every five minutes while its Git tab is open in an attached workspace.
  Linked worktrees share one schedule per remote. Automatic fetch runs without prompts and
  retries failures. Hover over **Refresh** for the last update. Use **Fetch** to sign in.
- Pruning is on by default. When a branch disappears on the remote, Witty removes its local
  remote-tracking ref, such as `origin/topic`. Local branches, tags and working files stay
  in place. **Upstream gone** means you can choose another upstream or publish the branch again.
- Open **Fetch** to change the defaults or select **Override for this repository** and save
  a separate schedule for its worktrees. **Fetch once** has its own prune checkbox.
  Right-click **Remotes** for **Incoming and outgoing**.
- **Pull** requires a branch and an explicit strategy. **Fast-forward only** stops when the
  branches have diverged. **Merge** combines the histories and **Rebase** replays local commits.
- **Push** lets you choose a local branch or tag and the destination name, including a new one.
  Check both before confirming. You can also set a branch's upstream. Under **Advanced**, **Force with lease** and
  **Delete remote ref** depend on the remote tip shown in the review. If it moves, review again.
  On a remote branch, **Delete local tracking ref** removes only your local copy of the ref.
  **Delete remote branch** requests deletion on the server.
  If a normal branch push fails, **Fetch and compare** offers a reviewed fetch followed by
  a comparison of the selected local and remote branches.

Git can use your configured credential helpers, signing setup and SSH agent. Check a new SSH host
fingerprint with the server administrator before accepting. Witty sends each prompt answer once
and does not save it. Prompts expire after two minutes. A helper or signing program that needs
its own window may require separate setup.

### GitHub and GitLab hosting

Witty integrates with GitHub (through the installed `gh` CLI) and GitLab (through the installed `glab`
CLI), including self-hosted instances. Hosting requests run only when you open **Hosting** or **Hosted
Repositories** and refresh; Witty never polls in the background, never stores tokens on disk, and keeps
every local Git workflow working offline.

- **Connecting and switching accounts:** Choose **Sign in…** (or **Sign in in terminal…** in the Git
  picker), choose GitHub or GitLab, and enter a hostname (`github.com`, `gitlab.com`, or a self-hosted
  host). Witty opens a new terminal tab running `gh auth login --hostname <host>` or
  `glab auth login --hostname <host>`. Afterward, click **Refresh** to pick up the account.
  - On GitHub, you can switch between multiple accounts on the same host without changing `gh`'s global
    active account.
  - On GitLab, `glab` currently supports one account per hostname (multiple accounts on the same host
    are tracked in #754).
  - Non-secret account preferences are stored in `~/.local/state/witty/hosting-prefs.json`; credentials
    remain in `gh` and `glab`.
- **Discovering, cloning, creating and deleting repositories:** In the Git picker, expand **Hosted
  Repositories** to browse or search repositories for the chosen `(host, account)`.
  - Choose **Clone HTTPS** or **Clone SSH** to pre-fill Witty's checked **Clone** form.
  - Choose **Create repository…** (or **Create… → New Hosted Repository…** in an open tab) to review
    the provider, host, account, owner/namespace, name and visibility before creating it. Afterward,
    Witty offers **Clone…** in the picker or **Add as remote…** in an open repository.
  - Choose **Delete repository…** to start a permanent deletion review. You must type the exact
    `<host>/<owner>/<repo>` string to enable **Delete hosted repository**; cancelling leaves the hosted
    repository untouched. Removing a local Git remote under **Remotes** never deletes the hosted
    repository.
- **Issues, pull/merge requests and review checkouts:** In an open, approved Git tab, open **Hosting**
  in the sidebar (or inside **More** on narrow windows) to switch between **Pull Requests** (or **Merge
  Requests** on GitLab), **Issues**, and **Notifications** (GitHub only).
  - Filter by state, text, or **Mine**, and step through pages with **Prev** and **Next**.
  - Choose **Create…** to open a new issue or pull/merge request on the matched remote.
  - Choose **Open in browser** to open a validated link pinned to the configured host.
  - On a pull or merge request, choose **Check out ▾** to **Check out branch…** in the current worktree
    or **Check out in new worktree…** into a new linked checkout. Both go through Witty's reviewed local
    Git write path, checking for uncommitted changes, branch occupancy and destination safety.
- **GitHub notifications:** Open **Notifications** under **Hosting** to view unread or participating
  threads, open targets in the browser, or mark threads as read. An unread count badge appears on the
  **Hosting** row once notifications are loaded.
- **Offline, rate-limit and revoked-session handling:** If a CLI is missing, a session expires (`401`),
  a provider rate-limits requests (`429`/`403`), or you are offline, **Hosting** shows an inline banner
  with recovery actions while **Working Copy**, **History** and **Terminals** continue working normally.

#### Provider capabilities and limitations

| Capability | GitHub (`gh`) | GitLab (`glab`) |
| --- | --- | --- |
| Self-hosted instances | Yes (`gh auth login --hostname …`) | Yes (`glab auth login --hostname …`) |
| Multiple accounts on the same host | Yes | One per host (#754) |
| Search and list repositories | Yes (paginated) | Yes (paginated) |
| Clone repository (HTTPS / SSH) | Yes | Yes |
| Create repository | Yes (user or org) | Yes (user or namespace/group) |
| Delete repository (typed `<host>/<owner>/<repo>`) | Yes (requires `delete_repo` scope) | Yes (requires maintainer/owner permission) |
| List, filter and create issues | Yes | Yes |
| List, filter and create PRs / MRs | Yes (Pull Requests) | Yes (Merge Requests) |
| Open item in browser | Yes | Yes |
| Check out PR / MR (branch or new worktree) | Yes (`refs/pull/<n>/head`) | Yes (`refs/merge-requests/<n>/head`) |
| Notifications (list, open, mark read) | Yes (requires `notifications` scope) | Not supported |
| Offline local Git work | Always available | Always available |

Bitbucket is not yet supported (#753).

### Rewrite and recover history

Right-click the **oldest commit to include** in History. Open **Interactive rebase** and
choose the first command to load the range. The quick actions in the same menu preselect
**Reword**, **Edit**, **Squash into parent**, **Fixup into parent** or **Drop** for the clicked
commit. Squash and fixup include its parent in the plan. The range ends at this checkout's HEAD. Check the order from oldest to newest
and the destination before starting. Rewriting a published branch changes commit IDs for everyone
using it.

- Move rows, keep a commit with **Pick**, change its message with **Reword**, or remove it with
  **Drop**. **Squash** combines a commit with the preceding one and lets you edit the message.
  **Fixup** keeps the earlier message. **Autosquash** proposes where matching fixup, squash and
  amend commits belong. Review the resulting list.
- **Edit** pauses Git at that commit. Amend it in the commit editor or choose **More → Split HEAD**.
  Check the paths for the first commit, leave the rest for the second and enter both messages.
  Split requires a single parent and 2–512 changed paths. It keeps the final tree and author,
  skips commit hooks and removes the original signature. For a split
  within one file, you can instead use a mixed reset to the parent outside a rebase and stage
  the parts separately.
- If a conflict interrupts the replay, [resolve it](#integrate-and-resolve-conflicts), then
  choose **Continue** or **Abort** above the file panes. You can reopen the worktree to resume. A plan can
  include up to 64 commits with messages up to 8 KiB each. Supported two-parent merges keep
  their topology and have restricted edits. Unsupported ranges are rejected before starting.

Right-click the destination commit and choose **Reset … to here** to move the current tip. Soft leaves the index
and working files alone. Mixed resets the index too. Hard also replaces tracked working files.
**Save uncommitted work first.** Before reset, split or interactive rebase, Witty shows the old tip
and creates a local ref under `refs/witty/recovery/` when you confirm. That ref can recover commits.
It cannot restore uncommitted edits or staging choices. **More → Reflog and recovery** creates a
new branch from a saved tip, reflog entry or lost commit without switching branches. Git may
already have pruned a lost commit.

**More → Bisect** starts with a known good and a known bad revision. Test the checked-out
revision, then reopen Bisect and mark it **Good**, **Bad** or **Skip**. Skipping can leave several
possible first bad commits. Use **Reset** in Bisect to return to the original checkout.

To share a change without rewriting history, use **More → Export patch** for tracked unstaged
changes, staged changes or a single non-merge commit. **Import patch** checks applicability and
then applies and stages the change after review. Use absolute paths and patches up to 512 KiB.
Right-click a commit and choose **More actions → Export ZIP** to write its tracked files to a new archive of
up to 15 MiB. Both exports require a new file name.

### Repository settings and local tools

Open **More → Repository settings**. Witty saves these preferences in its private state for
this repository and its linked worktrees. Each tab keeps its own selection and unsaved edits.
**Forget Repository** revokes approval separately.

- Under **Identity profiles**, add names and email addresses. Pick one for commits made through
  the Witty commit editor, or select **Use Git defaults**. Amend keeps the original author unless
  you explicitly override it. These choices leave Git's own configuration alone.
- Under **Issue links**, enter an HTTPS address such as `https://example.org/issues/{id}`.
  Select a number from the displayed commit subject or type one. Check the address before
  opening it in your browser.
- Under **Actions and diff**, give each action a name, an absolute path to a trusted program
  outside the repository and a scope. Enter one argument per line, without shell quoting.
  Put each placeholder on its own line. All scopes accept `{root}`. File actions require
  `{path}` for an absolute working path and commit actions require `{commit}` for the full ID.
  External diff uses `{old}` and `{new}` for temporary copies. A missing side is empty. Choose a
  tool that waits until you close its window. Edits to copies are discarded. Save the definition
  before choosing **Review and run**. Programs run on the server with your permissions and have
  a five-minute limit. Keep secrets out of saved arguments.
- Choose **Edit .gitignore** or **Edit .gitattributes** under **More** for the current checkout's
  root file. Save leaves the change unstaged. The editors accept regular UTF-8 files up to
  128 KiB. If another program changes the file, copy your edits before discarding and reopening.
- Select a changed file in Working Copy or a file comparison in History. **Compare images** shows
  PNG or JPEG previews side by side, with original dimensions. Each input is limited to 7 MiB,
  8,192 pixels on either edge and 16 megapixels. Each preview fits within 512 × 512 pixels.
  The 7 MiB input limit also applies to external diff.

### Submodules and optional Git tools

- Right-click a submodule for **Initialize**, **Update** and **Sync**.
  Open the child in a separate tab and approve its own repository. Right-click **Submodules**,
  choose **Manage submodules**, then use **Find parent**
  and **Return to parent** to revisit the enclosing worktree.
- **More → Git LFS** requires Git LFS on the server's PATH. Track a pattern, review the
  resulting attributes file, fetch objects, pull them into the checkout, list locks or lock
  and unlock a file. Check the remote and endpoint before confirming. If another user holds a
  lock, contact the owner before retrying.
- Right-click a tag for **Verify tag signature**, or a commit for **More actions → Verify commit
  signature**. Configure the verifier and
  trusted keys for the signature format in Git on the server.
- **More → Git-flow** requires the AVH edition of git-flow on the server's PATH. Initialize the
  workflow or start and finish a feature, release or hotfix. Finish keeps the source branch.
  Publish changes separately through the remote controls.

### If an operation stops

A review expires after five minutes. If a file or ref changes while you decide, refresh and review
the new state. Other programs can still write to the repository while Git runs. **Cancel** can
interrupt Git after some changes have landed. Check **Details**, the working files and relevant
refs, including the remote tip after a dropped connection, before trying again.

Witty warns before closing or moving a tab with a draft or a running command.
Use **Move to Workspace** in the tab menu if dragging is blocked. Switching workspaces in the
same window keeps your drafts. Moving a workspace to another window loses them. **Move here**
warns whenever the other workspace has a Git tab because only the original window can see
its drafts.

Drafts stay in window memory and are absent from saved layouts. On reattach, the same running
server can report an operation still in progress or its recent result. It keeps up to 32 results
in memory. After a server restart inspect the repository itself. Witty never automatically
repeats a commit or push.

### Compare commits

In **History**, branch labels match the graph line. Tags use its color for their border, icon and text.
Hover over a row or a count such as **+3** to see every label on that commit, including the visible ones,
along with the author, date and full commit ID.

A star marks the default branch and its remote-tracking branch. Witty uses the default reported for
the selected repository by GitHub or GitLab when available in this window. Otherwise it uses the
remote's locally recorded HEAD. With no remote selected, Witty uses the only recorded remote HEAD
or prefers `origin` if several are available. Opening History makes no hosting request.

Choose **Older** and **Newer** to page through history. **Refs** searches branches, tags and stashes.
Pin up to 16 frequently used refs at the top of that list. The text field above the graph filters the
visible page by subject, author, ref or ID. Clear it to see the graph again.

Use **Search history** for a message, author, commit ID or prefix, dates or a repository-relative
path. Dates use the committer's day in UTC, including both endpoints. The search uses the starting
ref selected under **Refs**. Choose **Reset** to return to all refs.

Click a commit and Ctrl-click a second commit (Command-click on macOS) to compare them.
**Changes** highlights both graph rows and lists the files that differ. The lower row in the
graph is **From**, and the upper row is **To**. Choose **Swap** to reverse the comparison.
Right-click either highlighted row to view the full diff or copy both commit IDs or summaries.
With a graph row focused, Ctrl+C copies IDs and Ctrl+Shift+C copies summaries. Use Command
for Ctrl on macOS.
**Save commit range as patch** exports the difference from **From** to **To**. To export a
single commit, right-click it and choose **Save commit as patch**. A merge compares against
its first parent.

- **Cherry-pick** starts an editable list with just the two selected commits in comparison order.
- **Cherry-pick range** follows first parents from **To** back to **From** and queues the
  commits after **From** through **To**, oldest first. The history page must contain that chain
  and the queue can hold up to 64 commits. Check the order before confirming.
- **Drop** opens an interactive rebase with only the selected commits marked for removal.
  For one commit, choose **Interactive rebase → Drop**. Review all steps before rewriting a local branch.
  Choose a linear section of history with at least one commit to keep.

To choose the starting point yourself or compare branches, use the context menu.

1. Right-click the older commit or a sidebar branch and choose **Compare → Mark for comparison**.
2. Right-click the other commit or branch. **Compare → Compare with marked** shows the difference between
   their trees. **Compare from merge base** shows what changed on the second side since their
   common ancestor. Witty asks you to choose another comparison if there is no single merge base.
3. Choose **Changes** for the changed paths, then a path for its patch. A rename shows both names.
   **File Tree** browses all the files at the destination commit. You can also double-click a graph row
   to open its tree.

### Trace a line

From **Working Copy**, choose a file and then **File History** or **Blame**. These read the version
at HEAD, using the old name for a staged rename. You can also open a file from a commit's **File Tree**
and choose **Blame** there. **Folder history** shows changes under a directory. For individual
files, **Follow file renames** in the search form uses Git's rename detection.

Choose a line or enter its number and press **Go**. **Commit** shows the commit that introduced it.
**Parent** follows Git's previous filename into the parent. Unchanged lines track insertions and
deletions above them. If a line was inserted or replaced, Witty labels the nearest position. A
limited comparison can give only an approximate position.

The **Back** and **Forward** arrows return to recent selections, including the original graph row and page
filter. In the File Tree and File Browser, they also restore expanded folders alongside the file preview.
On refresh, History keeps **Commit**, **Changes** or **File Tree** selected and looks for the same
revision on the refreshed page. File Browser follows HEAD. Witty reopens folders and file previews
when it can find them in the new lists. If a selection expires, reopen it from the current list.

### Read a diff

- Choose **Unified** or **Split**. Use **Options** to set the number of context lines, show spaces
  and tabs, or ask Git to ignore whitespace. **Find** searches the received text. The hunk
  buttons move between groups of changes. In a narrow pane they move under **Options**.
- **Copy** copies the whole received patch. Select a line, then drag or Shift-click to extend the
  selection. Right-click for **Copy line** or **Copy lines** without the gutter and patch markers.
- **Open in Editor** and **Edit working file** open the file currently checked out in this worktree,
  at the selected line when supported by your [editor](links.md#what-opens-where). They require
  an existing, regular text file. A terminal editor opens in a new tab at the worktree root.
  There is no checked-out file in a bare repository.

### Review limits

Witty marks partial results. The sidebar holds up to 128 worktrees, 128 submodules and 4,096
branches, remote entries, tags and stashes in total. Working Copy lists up to 1,024 changed paths.
History shows 128 commits per page and up to 32,768 results per search. Narrow a large result with
a ref or search term. A graph can show 32 lanes. Filtered lists omit edges across missing commits.

Trees, changed paths and source text page in groups of up to 1,024 entries. A preview starts at
512 KiB. **Show more** raises the limit to 4 MiB for a patch or 2 MiB for a file. Blame requires
a text file of at most 2 MiB. Source lines show up to 4 KiB each. Binary files and images have
a summary. The diff displays up to 100,000 rows and highlights up to 65,536 matches.

## Branch label and repo marker

Each terminal tab takes its title, agent icon, branch and repo colour from its first pane, the one at the top
left. Splitting the tab or focusing another pane changes none of them. When the first pane closes or you
rearrange the panes, the pane now at the top left takes over. Unless you rename the tab, a Git tab
shows the branch (for example, **Git · main**). A File Browser tab shows the worktree path at
the root, for example **Files · ~/projects/api**. Open a folder or preview a file to see its repository-relative path, such as
**Files · src/main.rs**. Long paths keep the end so the filename stays visible.

Hover anywhere on a tab to see its workspace and, for every pane, the title, status, agent and message,
folder, worktree if it's a different folder, full branch name and profile when available. On a split tab, the
tooltip marks the focused pane. If the window is too short for every pane, the last line counts the rest.
On a Git tab, **Last status** comes from
the most recent refresh. Witty remembers recent Git tab details across workspace switches in the
same window. Before a tab's first refresh, a terminal in the same checkout can supply the worktree
and full branch name.

Claude Code, Codex and Antigravity show an icon before the tab title when they run in the first pane. Only tabs with an icon use the extra space. To hide the icons, turn off
**Settings → Tabs & Windows → Show agent icons** ([`tabs.show_agent_icons`](settings.md#tabs)).

When Witty detects an agent in the first pane, the tab hides the branch by default.
The tooltip still shows the full branch name. To put the branch back, turn on **Settings → Tabs & Windows →
Show Git branches on agent tabs** ([`tabs.show_agent_branches`](settings.md#tabs)).

- **The branch** normally follows the title, shortened to 24 characters with `…`. A detached `HEAD` shows `@` and
  a short commit ID. Terminal labels use the first 7 digits and the Git view uses 8. A terminal outside a
  repository shows nothing.
- **The repo marker:** a small dot before the tab's close button, or a line along the tab's bottom edge (the
  `tabs.repo_marker` setting: [`dot` or `underline`](settings.md#tabs)). The colour comes from your colour scheme's palette (red, green,
  yellow, blue, magenta and cyan, normal and bright) and is chosen by the repository, so it is the same in every window
  and after a restart. Two repositories can share a colour. A tab outside a repository has no marker.
  **Help › Tab markers** explains the markers on a tab.
- **On another machine or in a database:** while Witty knows [the host](agents.md#on-another-machine) or
  [the database](agents.md#in-a-database), the tab shows no branch and no repo marker, because they describe the local
  folder. In the tooltip, **Connected to** and the host or database take the place of the folder, worktree and branch.
  A database client that names no database or host keeps all of these.
  The terminal stays in its workspace, and new tabs and splits still open in the local folder.

## How repositories and worktrees are recognised

Witty asks `git` where a folder's repository keeps its data. Worktrees with the same Git common directory
share a colour and count as one repository for automatic workspace placement. Each shows its own branch.
Opening a Git tab keeps you in the current workspace.

- A repository's name is the name of the folder that holds its `.git`, or for a bare repository its folder's name
  without `.git` (`proj.git` is `proj`).
- A submodule is a repository of its own, named after the submodule.
- Inside a bare repository or inside `.git`, the terminal is in the repository but in no worktree.
- When Git refuses to read a repository, for example because of its ownership (`safe.directory`), the
  terminal label stays blank. A Git tab reports that it could not open the repository.

The context updates when a terminal's folder changes, at each prompt (at most once a second per terminal), and within
about 2 seconds of a branch switch made elsewhere, for example in another terminal or an editor.

## Workspaces

The **Workspace** menu holds:

- **New Workspace…**, **Rename Workspace…** and **End Workspace…** (see [Ending a workspace](#ending-a-workspace)).
  New Workspace asks for an optional name and [directory](#choosing-a-directory). Cancel creates nothing.
  Witty uses the name you give it, the repository name when associated with a Git repository, or a generated
  two-word name such as `brave-otter`. A workspace you rename keeps its name.
- **Switch to Workspace:** every workspace, the current one checked. One shown in another window is marked
  "(in another window)".
- **[Workspace Manager…](#workspace-manager)** and **Open Overview**.
- **Move Tab to Workspace:** the other workspaces, then New Workspace.
- **Scratch Terminal** and **Promote Scratch to Tab**, as before.

In menu mode, Switch to Workspace is `w`, and its workspaces are numbered.

### Workspace Manager

Choose **Manage** in Overview, press **Ctrl+Shift+E** or open **Workspace → Workspace Manager…** from any window.
You can also use the workspace switcher or search the command palette for **Workspace Manager**. The list includes saved folders and running workspaces.
Type to filter by name or path. Click a row to open it, or use **↑** and **↓** to select a match and
press **Enter**. The status column shows which workspaces are running and which one is current.
A running workspace opens in its existing location.
For a saved folder without a running workspace, Witty starts the default profile there using the
[usual directory rules](#choosing-a-directory).

- **Add workspace…** saves a single folder, with or without Git. Type a path such as `~/projects/api`
  or pick a subfolder. **Home** returns to your home directory and **↑ Up** goes to the parent folder.
  **Browse…** lists the folders at the path you typed. Choose **Add** to save the folder.
- **Add scan root…** searches that folder and its subfolders once. Add as many roots as you need.
  Witty finds Git repositories, including nested repositories, without invoking Git.
  It skips linked worktrees, Git’s internal folders, and directory symlinks inside the tree.
  To list a linked worktree separately, use **Add workspace…**.
- Right-click a root or use its **…** menu to **Rescan directory** or **Remove scan root**.
  **Rescan all** refreshes every root. Removing a root drops its results unless another root or a direct
  reference also supplies them.
- Right-click a workspace or use its **…** menu and choose **Remove from manager** to hide the entry
  across restarts and rescans. Files and running terminals stay in place. Check **Show hidden** and
  choose **Restore** from the same menu to bring it back.

Witty saves the list in `workspace-manager.json` in its state directory. Opening the manager reads this
list without scanning. Reopen it to see changes saved by another window.
You can rebind `workspace_manager` under Settings → Shortcuts.

### Choosing a directory

Use **Browse…** or type an absolute path, `~` or a path starting with `~/` in **Directory**.
The first terminal starts there. If Git recognizes
the directory as part of a repository, Witty associates the workspace with the repository shared by all
its worktrees. For example, choosing `/projects/api` also covers a linked worktree at `/scratch/fix`.
New and reopened terminal tabs in those worktrees go to this workspace even with **A workspace per repository**
off. The same [lookup timeout](#auto-workspace-per-repo) applies. Existing tabs stay put.

The selection survives a restart and stays fixed when a shell changes directory. An explicit selection
takes priority over automatic grouping. If two chosen directories share a Git repository, the first
workspace keeps the repository. Leave **Directory** blank to use the usual profile and terminal folder rules.

### Zoom and swap panes

Use **Pane → Zoom Pane** or right-click a pane and choose **Zoom Pane**. The pane fills the
tab until you choose **Restore Panes** on the tab bar or run **Zoom Pane** again. Escape still
goes to the terminal. The other programs keep running, and the tab and Overview still show
attention indicators.

To focus a neighbor, use **Alt+Arrow** or **Pane → Focus Pane**. **Pane → Swap Pane** exchanges
two positions and keeps focus on the same terminal. The pane menu and each pane’s context menu
offer the same directions. When several panes share an edge, the longest overlap wins, with
ties settled in reading order. Directions with no neighbor are unavailable.

Changing tabs, splitting, swapping or focusing a different pane ends zoom. A reconnect restores
the split layout. [Assign shortcuts](keyboard.md) to zoom and swap if you use them often.

### Stacks and floating panes

Use **Pane → Stack with…** and choose **Stack** next to another terminal in the tab.
The members share one slot. Select a name on the strip to switch members. A dot and
status text mark a member that needs attention. The dialog also offers **Focus** to
reach another pane directly, including a hidden member or a floating terminal.

Choose **Pane → Float** to keep a terminal over the tiled area of this tab. A floating
pane has **Pin** and **Dock** controls. Witty gives it 60% of the tab's width and height
and staggers the first five title bars. Additional panes reuse those positions. Choose
**Pane → Stack with…** and **Focus** to reach a covered pane. Focus raises it within its group.
Pinned panes stay above unpinned ones while you work in the tab. Use **Unpin** to undo
that choice. Moving an individual terminal out of the tab clears its pin. Scratch stays
separate from these panes.

Choose **Pane → Dock** to return a floating pane or a stack member to its original split
position. Closing a member leaves the other programs running. A stack of one returns to
an ordinary pane.

### Save and open a layout

**Workspace → Save Layout…** saves the workspace's terminal tabs under a new name.
The preview shows how each tab splits, its profiles and folders, stack and floating
members and which activity panels open. Scratch and Git tabs stay outside the template.

Choose **Workspace → Open Layout…**, select a name and choose **Review…**. Check the
folders before selecting **Start workspace**. Witty opens a fresh workspace in this
window. Your previous workspace is still available in the workspace list.

- Witty looks up profile names in your current settings. Restore a missing profile
  before opening the layout. A pane without a profile starts a plain shell.
- A saved working folder takes precedence for this launch. The saved profile stays
  unchanged. When the folder was unknown the profile or default folder applies.
- Each launch starts fresh programs. No transcript, pending command, agent session ID
  or profile environment is saved in the template.

### Broadcast input in a split tab

Choose **Pane → Broadcast Input…** and check at least two panes. Each row shows its
position in reading order, terminal ID and profile when known. No pane starts selected.
Select **Start broadcast** to send typing and pastes to exactly those panes. Use the
**Stop broadcast** button above the tabs to go back to ordinary typing.

Each program receives input in its own terminal mode. If any selected pane requires a paste
warning, review the paste once before sending it to the group. A terminal that needs you
or holds a command for review is unavailable. Scratch, hidden panes and other tabs are
outside the group. Restore a zoomed split before starting.

Changing focus, opening the Overview, changing the pane list or reconnecting ends the
broadcast. A new permission request also cancels the group. Review a fresh list to resume.

### Moving tabs and panes

**Move Pane to Workspace** is in the **Pane** menu and a pane's context menu: the other workspaces, then New
Workspace. A pane can move only when it is not its workspace's only terminal; otherwise the Pane menu's submenu says
why and the context menu's entry is greyed out.

A tab's context menu has **Move to Workspace**. The command palette has "Switch to Workspace: *name*", "Move Tab to
Workspace: *name*", "Move Pane to Workspace:
*name*" (for the focused pane, when it can move), New Workspace, Rename Workspace and End Workspace.
Press **Ctrl+Shift+D** for `new_workspace`. You can bind `rename_workspace` and `end_workspace` under `[keys]`.

In the [Overview](notifications-and-tray.md#the-overview), a terminal's row menu has **Move to New Window**, **Move
to** each other workspace, **Move to New Workspace** and, when the terminal is in a repository whose workspace is not
its own, **Move to *repo* workspace**, named as [the move offer](#the-move-offer)'s button is. They follow the same
rule as Move Pane to Workspace: not for a workspace's only terminal. Move to New Window moves only that terminal,
never the panes beside it (a terminal alone in its tab takes the tab), into a new workspace and opens a window on it;
Shift+Enter on the row does the same. In `"window"` mode a new workspace opens a window anyway, so the row menu leaves
out Move to New Workspace there; in `"single"` mode it leaves out Move to New Window. To move a whole tab, use **Tab →
Move Tab to New Window** or drag the tab out.

**Move Tab to Workspace** works even for the last tab. The tab and its running programs move together.
The empty source workspace ends, including its scratch terminal. If that terminal is busy, promote it to
a tab or close it first. When the destination has no other window, the source window follows the tab.
A moved pane becomes the last tab in its destination.

For other moves, the destination determines what happens next.

| Destination | Freeform and Single window | Window per workspace |
|---|---|---|
| Active here | The tab stays in view. | The tab stays in view. |
| In another window | The tab moves there. | The tab moves there. |
| Inactive here, detached or new | The workspace waits in the switcher. For automatic placement and “Move to *repo* workspace”, Witty switches to it. | A window opens for it. |

A window showing only the Overview follows the Freeform column in all modes.

A window says where a tab or pane went in a message at the bottom right, for 8 seconds, with a **Go to Workspace**
button and a close button:

| What happened | Message |
|---|---|
| moved to a workspace no window shows | "Moved to *name*." |
| moved to a workspace another window shows | "Moved to *name*, open in another window." |
| a new or reopened tab went to its repository's workspace, which another window shows | "Opened in *name*, in another window." |

Go to Workspace shows that workspace: in this window, in a new one in `"window"` mode, or by raising the window that
has it. The message goes by itself once this window shows the workspace, or when the workspace ends. While a dialog is
open it is hidden and its 8 seconds wait; a newer message replaces an older one.

## Ending a workspace

Ending a workspace ends all its terminals: every tab's, then its scratch terminal's. Each session goes to Recently
Closed with its last folder and the command it was running, as when you close a tab. The workspace is gone from the
switcher, the menus and the Overview.

- **Where.** **Workspace → End Workspace…** and the palette's End Workspace end this window's workspace. The workspace switcher has **End Workspace…** at its end, for this window's workspace too. In the
  Overview, every workspace row's menu has **End Workspace**, whether the workspace is in this window, in another
  window or detached.
- **Witty always asks first.** The question names the workspace and lists what ends: its tabs (from the Overview, its
  terminals) with "(running)" after each one running a program, then the Scratch Terminal if it has one. **End
  Workspace** ends it; Cancel ends nothing.
- **The window that shows it** does what [a window whose workspace ends](#closing-and-opening-windows) does. A
  detached workspace closes no window. Your other windows are not touched.

## Window modes

In **Settings → Workspaces**, choose how workspaces use windows. Each workspace belongs to at most one
window. Selecting a workspace in another window brings that window forward.

1. **Freeform** (`"switcher"`, the default) lets you open any number of windows and keep several workspaces
   in each. **New Workspace** adds one here. **New Window** starts a separate group. In the switcher, choose
   **Move here** beside another window's workspace to bring it into this one. The source window returns to its
   previous workspace or closes if it has none left. To split off the current workspace, choose
   **Move Workspace to New Window**. The tabs and running terminals move together.
2. **Single window** (`"single"`) keeps all workspaces in one window. When you change to this mode, Witty
   gathers open workspaces in the most recently focused window. Running `witty` again raises that window.
   New Window's shortcut makes a workspace there, and `new_terminal = "window"` opens tabs. Window creation
   commands disappear from menus. An Overview-only window can still open separately.
3. **Window per workspace** (`"window"`) gives each open workspace its own window. When you change to this
   mode, workspaces sharing a window open separately. **New Workspace** and opening a detached workspace
   each start a new window.

The switcher appears at the start of the tab bar by default in every mode. Enable **Hide the switcher
when this window has one workspace** to hide it until this window has another workspace. Workspaces in
other windows do not count. The **Workspace** menu and command palette remain available, including
**Move Workspace Here** in the Freeform command palette.

## Auto workspace per repo

With `auto_per_repo = true`:

- **New tabs go to their repository's workspace.** A new tab, and a session reopened from Recently Closed, opens in
  the workspace of its folder's repository; Witty creates that workspace, named after the repository, if there is
  none. A folder outside any repository opens in the current workspace. Where the tab is then seen follows the table
  above. Splits and the scratch terminal always stay where they are.
- **Placement waits up to 250 ms for the repository.** When New Tab starts in the focused terminal's folder and that
  terminal's repository is known for the folder it is in now, the tab is placed at once. Otherwise Witty waits for
  `git` to answer, at most 250 ms, then opens the tab in the current workspace. A tab never appears in one workspace
  and then jumps.
- **A window's workspace adopts its repository.** A workspace with a single terminal and no repository of its own
  takes that terminal's repository when the terminal's repository becomes known or changes, if no other workspace
  belongs to that repository. It is renamed after the repository (`witty`, or `witty-2` when the name is taken),
  unless you renamed it. When that terminal moves into another repository, the workspace follows it under the
  same rules; leaving every repository keeps the last one.

### The move offer

When a terminal `cd`s into a different repository, a toast appears at the bottom right for 8 seconds: "This terminal
is now in *repo*", with a **Move to *repo* workspace** button and a close button. The button moves the terminal (its
tab, if it is alone in the tab) to that repository's workspace, creating it if needed. It names the workspace the
terminal goes to:

| The repository's workspace | Button |
|---|---|
| there is one | **Move to *that workspace's name* workspace** |
| there is none yet | **Move to *repo* workspace** |
| there is none yet, and another workspace has the repository's name | **Move to a new *repo* workspace** |

The toast appears only with `auto_per_repo = true`, and not:

- for a terminal alone in its workspace (one tab holding only it): its workspace adopts the repository instead, if it
  can;
- when the terminal's workspace already belongs to that repository;
- for a branch switch, a move between worktrees of one repository, or leaving a repository;
- for the scratch terminal;
- again for the same terminal until its repository changes again.

A newer offer replaces an older one, and turning `auto_per_repo` off takes it away. While a dialog is open the toast is
hidden and its 8 seconds wait. A "Moved to" message shows above or below it, never over it.

## `git` must be installed

Witty runs the `git` program found on the Witty server's `PATH`, and your git configuration applies. Without it,
terminals have no context: no branch labels, no repo markers, no placement by repository and no offers. Witty shows no
notice; the server logs one line and checks again every minute.

Automatic terminal labels use `git rev-parse` at low priority, with a two-second limit and no prompts.
Most refreshes read the branch directly from `HEAD`. A failed lookup leaves the folder without context
for a while.

[Git tabs](#git-tabs) use additional local commands after approval. They need Git 2.45 or newer, the
first with `--no-lazy-fetch`; with an older one the tab names the version it needs and the one it found.
History and blame use the actual objects, ignoring replacement refs. Witty disables pagers, optional
locks, prompts, lazy fetching, hooks, external diff programs and text conversion for these reads.
Your repository's configuration and Git's ownership checks still apply.

## Known limits

- **What counts as running.** Closing a tab or a pane, and the Overview's Close Terminal, ask first only if the close
  would end a running program, in what you close or in the scratch terminal that ends with the last tab. Witty looks at
  the moment you close: a program you just started counts, and one that just ended does not. If another dialog is open
  by then, nothing closes and a notice says so. End Workspace lists every terminal and marks the running ones
  "(running)", as of at most half a second before. Closing a window ends nothing, so it never asks. These count as
  running:
  - a program in front of the shell, also a nested shell or `sudo -s`;
  - the command a terminal was started with (a profile's), also after an upgrade or a crash;
  - a program that replaced its shell with `exec` (`exec vim`, `exec claude`), when the shell has
    [shell integration](shell-integration.md);
  - an agent in the background of its shell, started with `&` (`claude &`) or stopped with Ctrl+Z, within 2 seconds.

  These do not:
  - a shell at its prompt, with or without shell integration, also one that replaced another (`exec fish`,
    `exec $SHELL`, or a shell started from another's startup files);
  - a shell running a loop or a command of its own (`while :; do :; done`, `read`);
  - a program started with `exec` in a shell without shell integration, or before an upgrade or a crash after which
    Witty took the terminal over;
  - a command you typed that the shell has not read yet;
  - any other program in the background.

  Two cases it can get wrong: a shell Witty does not know (`yash`, or busybox's), started with `exec` from a shell with
  shell integration, counts as running from then on; and an agent started in the background through a slow launcher
  (`npx claude &`) may be missed.
- **Window size and position are not remembered.** Every window opens at 1280×800, where the desktop places it. After
  a restart, restored workspaces open in windows only as you open them.
- **A folder on an unresponsive network mount keeps its last context.** Witty waits at most a second for each check
  of a folder; one that does not answer is tried again later, with growing pauses, and other folders on that mount are
  then mostly skipped without a wait. When many such folders hang at once, context pauses for every terminal until one
  answers.
- **Folders outside any repository** start `git` on every lookup, and so do folders under an empty or broken `.git`
  folder inside a repository.
- **A workspace holds at most 1,024 terminals.** A new tab, split, scratch terminal, reopened session or moved tab past
  that is refused with a notice.
