# Getting started

[Install Witty](install.md) if you haven't already.

## Start Claude Code

Open Witty from the app menu or run `witty`. Go to your project folder and type `claude`.
You can also open **▾** on the tab bar and choose [Claude Code here](shell-integration.md#profiles).

The first time Witty sees you start Claude Code by hand, it asks about [hooks](agents.md#claude-code)
for instant activity updates. It shows exactly what it would add to your Claude Code settings.
Nothing goes into those settings unless you choose **Add**. Choose **Not now** to be asked again after
the Witty server restarts, or **Never** to stop the questions. The built-in profile supplies hooks
just for that process.

## Follow a task

Ask Claude Code to run your project's tests. Watch the [marker on the tab](agents.md#status-markers).

- A blue ring means **Working**.
- An amber dot means **Needs you**. Claude Code may be asking permission to run a command.
- A green dot means **Done**. Looking at the terminal in a focused window clears it.

Witty [names the tab](agents.md#the-tab-title) after the session unless you've named it yourself.
Once Claude Code runs a shell command, click **“N commands”** in the menu bar or press **Ctrl+Shift+Y**
to see what it ran in the [activity panel](agents.md#the-activity-panel).

## Answer a question

Reply in the tab or press **Ctrl+Shift+O** to open the [Overview](notifications-and-tray.md#the-overview).
Select the terminal, press **Ctrl+Tab** until the preview has the keyboard, then type your reply.

By default, if no Witty window has focus when Claude Code needs you, Witty sends a
[desktop notification](notifications-and-tray.md#notifications). Click it to go straight to the tab.

## Come back later

[Close the window](workspaces.md#closing-and-opening-windows) to detach the workspace.
Its terminals keep running. By default, running `witty` opens the workspace you detached most recently.

Next, try [running agents in worktrees](agents-in-worktrees.md), see
[what keeps running](keep-terminals-running.md) or look up [keyboard shortcuts](keyboard.md).
