# Keep terminals running

Close the window to leave a job running. Run `witty` to return to the most recently detached workspace
with the default window settings.

| What happens | Running programs | What comes back |
|---|---|---|
| Close a window | Keep running | The same terminals when you reattach the workspace |
| Server crashes on Linux while its `witty-keeper` is still running | Keep running | The saved layout with live terminals on blank screens |
| A program in a terminal is killed for using too much memory, on Linux with systemd | The others keep running, and so does that terminal's shell | Nothing closes. On systems that use `systemd-oomd`, that whole terminal can close, and the others keep running |
| **Upgrade…** on Linux | Keep running | Windows reopen, normally with text and scrollback intact. Inline images clear |
| **Restart Now…** | End | Detached workspaces with fresh shells in the saved folders |
| Log out or restart the computer | End | Detached workspaces with fresh shells in the saved folders |
| **File › Quit and End Everything** | End | One new tab. Witty clears the saved layouts |

Witty never saves the screen or scrollback in the layout. **Upgrade…** can pass them directly to the new
server. Crash protection requires `witty-keeper` to be installed, to have started the server and to still be
running. Without it, a crash ends programs and you get fresh shells on restart.

After **Upgrade…** from a version that couldn't survive a memory kill, only the terminals you open from then on
have this protection. The server and the keeper have it once you choose **File › Quit and End Everything** and
start Witty again. Until then, running out of memory in an older terminal, or in the window you opened first, can
still end every terminal. If the new build has the same protocol version, Witty offers no **Upgrade…** and the old
server runs on, so nothing has this protection, new terminals included, until you choose
**File › Quit and End Everything** and start Witty again.

## Start at desktop login on Linux

In **Settings › Workspaces**, select **Start Witty server at login**. This is off by default.
Changing the checkbox takes effect immediately, even if you later cancel edits to the settings
file. The next time you log in, your desktop starts the server without opening a window.
Saved terminals start fresh shells. Their shell startup files run as usual. Commands from
the layout wait for you to review them. If there are no terminals to restore and no window
connects during the startup wait, the server exits.

Clear the checkbox to remove the entry. This leaves running terminals alone. Witty manages
only its own `autostart/witty-server.desktop` under your desktop configuration folder,
usually `~/.config`. If you edit that file or move Witty, check the entry yourself. Witty
leaves a different entry in place.

## Run this again?

When a fresh shell replaces a command or agent, Witty holds the command for you. For a known Claude Code
or [Codex](agents.md#codex) session it holds the command to resume that session. Nothing runs automatically.

When Witty asks “Run this again in *tab*?”, check the command. **Run** types it at the prompt,
**Don't Run** forgets it and **Cancel** keeps it for later. See
[After a crash, a reboot or an upgrade](workspaces.md#after-a-crash-a-reboot-or-an-upgrade).

## When will I see Upgrade…?

After installing a new build, open a new window. Witty offers **Upgrade…** only when the new build's
protocol version is higher than the running server's. Otherwise the old server runs until you choose
**File › Quit and End Everything**, which ends every terminal.

On Linux the keeper must also confirm that the old server can hand over its terminals. It must have
started that server, and the server must support **Upgrade…** and hold its hook socket and state lock.
If the protocol version is higher but the handover isn't possible, Witty offers **Restart Now…**.
Choose **Later** to leave the old server running. See [Upgrading to a new build](workspaces.md#upgrading-to-a-new-build).
