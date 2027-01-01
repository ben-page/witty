# Tabs that outlive their program — Design

Date: 2027-01-01
Status: Approved 2027-01-01
Issue: #880. Comes before #807 (ssh hosts in the New Tab menu), which uses it.

## Why

A tab whose program was launched by Witty closes when that program ends. Leave Claude Code by accident and the tab is
gone. Reopening it from Recently Closed starts a new conversation, although Witty saved the old one's id. An ssh tab
would close on a lost connection, taking the error and the output with it.

## Goals

- When an agent ends, its tab stays and one key resumes the conversation.
- When an ssh connection is lost or the sign-in fails, the tab stays and one key reconnects.
- A setting closes the tab or opens a shell instead.
- Reopening a closed agent tab continues its conversation.

**Non-goals:** programs typed in a shell (they return to its prompt already); restarting anything without being asked;
the list of ssh hosts (#807); changing what a reboot restores.

**Anti-goal:** a key meant for the ended program must never reach a local shell. Someone typing `rm` on a remote host
as the connection drops must not run it here.

## What the user sees

The output stays, and can be scrolled, searched and copied. A full-screen program's last screen goes, as when it quits
by itself. A bar appears at the bottom of the pane:

```
Claude Code ended.                          [Resume conversation]  [Open shell]  [Close]
Claude Code ended with status 1.            [Start again]          [Open shell]  [Close]
Disconnected from build-box.                [Reconnect]            [Open shell]  [Close]
```

- **Resume conversation** shows when Witty knows the agent's session and how to resume it. Otherwise the button is
  **Start again** and begins a new conversation. So it is after a resume that ended with an error before the agent
  reported a session, as when the conversation no longer exists.
- **All three act in the same tab,** with the earlier output above.
- **Open shell** starts the user's shell in the tab's folder. From then on it is an ordinary shell tab:
  it no longer belongs to the profile or the agent, and takes the usual colors.
- **Close** closes the pane, and the tab if it is the only one. It never asks: nothing is running.

### Keys

- **Enter** presses the first button. **Tab** moves between the buttons. Close Tab and Close Pane keep their shortcuts.
- **Every other key does nothing.** No single letter opens the shell: the rest of a half-typed word would land in it.
- The bar ignores keys and clicks for half a second after it appears and until the keys held then are released, as the
  questions that open by themselves do.
- A paste, a file drop, a broadcast and a message from an agent don't reach an ended terminal.

### When the bar appears

`after_exit` in `[[profiles]]`:

| Value | What happens when the program ends |
|---|---|
| `"ask"` (default with an `agent` or an `ssh` command) | The bar. For an `ssh` command, only after ssh's own error (exit code 255); any other end closes the tab |
| `"close"` (default for any other) | The tab closes, as today |
| `"shell"` | The user's shell starts in the same tab |

- An `ssh` command is one whose program is `ssh`. A script that runs ssh isn't, and can be set to `"ask"`: it then asks
  at every end.
- ssh ended by a signal, or with an exit code nobody could read, counts as a lost connection.
- It has a row on the profile's page in Settings > Profiles. It isn't allowed on a profile that runs the shell.
- #807 adds the same setting for the hosts in the New Tab menu, with `"ask"` as the default.
- With `"ask"`, a program that fails at once shows its error and the bar, in place of today's notice and closed tab.
- Closing the tab, ending the workspace and quitting never show the bar.

### Tab and Overview

- An ended terminal keeps its title and, for ssh, its host and its place in the Overview.
- Its status is **Failed** after a lost connection or an exit status other than 0, else none. Its message is "Ended" or
  "Disconnected".
- It doesn't count as a running program when a tab, a workspace or Witty is closed.

### Recently Closed

Reopening an agent profile's tab continues its conversation, when Witty knows the session and how to resume it. Today
it starts a new one. A start that fails puts the entry back, as now.

## Resuming

- **The window looks the profile up again by name,** as it does for Recently Closed, so its environment applies and is
  never stored. If the profile is gone, the agent's plain resume command is used.
- **The profile's arguments are kept,** such as `--model` or a permission mode. Today's resume command after a reboot
  drops them. Each adapter says how to resume with a given command line. Where that isn't safe (the profile names a
  prompt or a session of its own, or runs a wrapper), the plain command is used.
- **Start again** and **Reconnect** run the profile's command as it is now. If the profile is gone or there was none
  (#807), they run the command the tab was started with.

## Approaches

**What the user gets** (the owner chose 2):
1. A helper in the tab that runs ssh and prints its choices as text. Small, but it can't know an agent's session.
2. **A state of the terminal, with buttons, for agents and ssh alike (chosen).**
3. Always launching through a shell, so its end returns to a prompt. Simple, and offered as `"shell"`. As the default
   it fails the anti-goal, and it offers nothing to resume.

**How a tab lives without its program** (this design's call):
1. **A small waiting process takes the program's place (chosen).** Upgrades, crash recovery, saved layouts and the
   keeper all expect a terminal to have a process and a PTY, and with this one they still do. It costs one idle
   process per ended tab, and none for a running one. Replacing a terminal's process is new, and every restart needs
   it, whichever approach is taken.
2. A terminal with no process. Cleaner on paper, but each of those four parts, and every call to a terminal's handle,
   would need a case for it.
3. The user's shell, started at once and locked until chosen. It prints a greeting and a prompt under the last output,
   and every restart would leave one behind.

## How it works

### Replacing a terminal's program

This is new, and the largest part. The server starts the next program (the waiting one, the agent, ssh or the shell)
for the same terminal id, on a new PTY. Every step of this design uses this one operation.

- **The same screen:** the new program gets the terminal's own shared screen state, not a copy. Windows hold that state
  and are told to show a terminal only when the set they show changes, so a copy would leave them on a dead screen.
- **The same size:** the new PTY starts at the terminal's size, in cells and pixels. Today every PTY starts at 80 by 24
  and waits for a window to send a size, and a window sends one only when it changes. A resize that arrives during the
  replacement is applied to the new PTY.
- **The old program's end doesn't tear the terminal down.** The usual path removes it from the model and the windows.
- **Each start has a number.** An exit, an output event or a report from the agent host that belongs to an earlier
  program is dropped. That includes an exit held during an upgrade.
- **The keeper is told to close the old program's record before it gets the new one.** It refuses a second record for
  the same terminal, and the new program would then not survive a crash. Its messages don't change.
- **A start that fails leaves the terminal as it was,** ended, with a notice that says why. Today a failed start removes
  it. If the waiting process itself can't start, the tab closes as today.
- **The screen is made ready for the next program:** an unfinished escape sequence or synchronized update is dropped,
  and the alternate screen, mouse reporting, bracketed paste, kitty keyboard, hidden cursor, margins, character sets,
  text style and the program's own colors are reset. `witty-vt` has no such operation yet. A lost `tmux` or `htop`
  screen goes, and the output from before it shows. The next program starts on a fresh line.

### The ended state

- **It is in the model:** what ended, its exit status, its agent and session, and what can be started again. Windows
  get it in `TerminalView`, so the protocol version goes up. The session is noted before the agent is forgotten.
- **The waiting process** prints nothing and ends when it reads a line, such as `sh -c 'read -r _'`. If Witty ever lost
  track of the state, Enter would close the tab, so it can't get stuck.
- **It isn't an agent or a running program.** Claude Code is detected from the profile alone, so an ended terminal, and
  one that became a shell, must stop naming the agent to the agent host. The status engine and the close question
  don't count the waiting process.
- **The server refuses input to an ended terminal,** so the rule holds whatever a window sends.
- **It is saved with the layout in the turn that replaces the program,** so a crash right after can't restore the
  waiting process as an agent.
- **The bar covers no output:** the screen is drawn higher by the bar's height, and the terminal isn't resized.

### Upgrades, crashes and reboots

- **An ended tab in an upgrade or a crash keeps its bar.** After a crash its screen is blank, as every terminal's is.
- **A program that ends during an upgrade** gets its bar once the upgrade is over, since nothing starts meanwhile.
- **A program that ends while no server runs,** just after a crash, closes its tab and goes to Recently Closed, as
  today. Its conversation can be reopened from there.
- **After a reboot** the tab comes back as any agent's or command's does today: a shell, and "Run this again?" with the
  command.

## Known limits

- **Witty can't tell an accidental exit from a deliberate one,** so closing an agent for good takes one more step.
- With `"shell"`, keys typed just after the program ends reach the local shell. The setting's description says so.
- An agent that never reported its session can only be started again.
- To start a new conversation instead of resuming one, close the tab and open the profile again.
- ssh's exit code is 255 also when the remote command returned 255. That shows as disconnected.

## Checks

- **Model and status tests:** each value of `after_exit` with exit 0, 1, 255 and a signal, for an agent, ssh and another
  program; what is saved and restored.
- **Server tests:** input of every kind is refused while ended; a late exit of the earlier program changes nothing; the
  screen, scrollback, size and a window's view continue; restarting twice; a restart that can't start; a crash right
  after the program ended and right after a restart; an upgrade with an ended tab, and with a program that ends during
  it; the waiting process and the later shell are not taken for the agent; closing an ended tab asks nothing.
- **Emulator tests:** the next program's first output is whole after an unfinished sequence of every kind.
- **Adapter tests,** in the shared suite: resuming with a profile's arguments, and every case that falls back.
- **UI tests:** the bar in a split, in a pane too narrow for it, the half-second guard, Enter and Tab, a screen reader's
  announcement of the bar.
- **End to end,** with a stand-in agent and a stand-in `ssh`. No test starts a real agent or opens a connection.
- **By hand, in a disposable conversation:** leave and resume Claude Code, Codex and Antigravity.

## Order

1. Replacing a terminal's program, with no visible change.
2. The waiting process, the setting and the bar, with **Start again**.
3. Resuming agents, and Recently Closed.
4. ssh: **Reconnect** and the exit code rule. #807 follows.
