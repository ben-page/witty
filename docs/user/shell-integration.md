# Shell integration and profiles

Witty can learn from your shell which command is running, where you are, and how each command ended. It uses this to
reopen a Recently Closed session and, if you ask, run its command again. It works for bash, zsh and fish.

You don't set anything up. Witty never edits your dotfiles.

## What Witty injects

Witty starts each shell with a small change to its arguments or environment, so the shell loads a script that Witty
ships. The scripts live in the `shell-integration` folder of Witty's private runtime directory (mode 0700). Each script
puts back every variable Witty changed to inject it, so programs you start from the shell see your original
environment. One variable stays on purpose: `WITTY_SHELL_INTEGRATION_DIR`, the scripts' folder, so the line in
[Load it by hand](#load-it-by-hand) works in any shell started inside Witty.

The scripts send marks to Witty: where each prompt starts, the command line, when a command starts and its exit
status, and the current folder. They print nothing else. They leave your prompt and `$?` alone.

Witty uses a reported folder only when it is on this machine. A shell over `ssh` may report its remote folder; Witty
ignores it, so a new tab or split from that terminal starts in the last local folder.

A shell without integration reports no folder, and Witty asks the system for it. If you start a shell with integration
inside it, the terminal follows the inner shell until that one ends, and then the outer shell again.

- **bash (4.4 or newer).** Witty starts bash with `--rcfile` pointing at its script. The script then reads the files
  bash would have read: `~/.bashrc`, or for a login shell `/etc/profile` and the first of `~/.bash_profile`,
  `~/.bash_login` and `~/.profile`. It chains any `DEBUG` trap and `PROMPT_COMMAND` you set. Older bash gets no marks.
- **zsh.** Witty sets `ZDOTDIR` to a folder with its own `.zshenv`. That file puts `ZDOTDIR` back as it was (unset
  stays unset), reads your `.zshenv`, and loads the script in interactive shells. zsh then reads your other startup
  files as usual. The script uses `preexec` and `precmd` hooks.
- **fish (3.1 or newer).** Witty puts its folder first in `XDG_DATA_DIRS`. fish reads `vendor_conf.d` from there and
  loads the script, which puts `XDG_DATA_DIRS` back as it was. The script uses fish's event handlers.

Witty injects only when the shell is exactly `bash`, `zsh` or `fish` and its arguments are only `-l`, `--login` or
`-i`. Any other shell or argument list starts as you wrote it.

Every shell Witty starts gets a random 32-character nonce in `WITTY_SHELL_INTEGRATION_NONCE`. The scripts copy it to
a shell variable that is never exported, and remove it from the environment. bash and zsh do this before your startup
files run, so nothing they start (`exec tmux`, `keychain`) inherits it, and it stays unexported under `set -a` or
`setopt allexport`.

## Failed commands

A red bar at the left edge of the terminal marks each command that failed, beside its prompt and command line.
Its output has no bar. **Previous Failed Command** in **Edit** jumps to the one before
([shell commands](keyboard.md#shell-commands-and-quick-select)).

A command failed when it ended with an exit status other than 0. Status 130 is left out: it means you stopped the
command with Ctrl+C. The bar stays with the command for as long as it is in scrollback.

To hide the bars, turn off **Mark failed commands** in Settings > Terminal, or write this in
`~/.config/witty/config.toml`:

```toml
[panes]
mark_failed_commands = false
```

Open terminals change at once. **Previous Failed Command** still works.

## Turn it off

In `~/.config/witty/config.toml`:

```toml
[shell_integration]
enabled = false
```

Witty then starts shells as you wrote them, without loading its script. It still sets the nonce and
`WITTY_SHELL_INTEGRATION_DIR`, so a line you added by hand ([Load it by hand](#load-it-by-hand)) still loads the script,
and that shell's commands are still tracked and offered for re-run. Remove the line too to turn tracking off.

Which setting applies depends on who starts the shell:

- **New Tab, Split, a profile and new windows** follow the setting of the client that opens them. The client reloads
  `config.toml` as you save it.
- **Shells the server starts itself** follow the server's setting, which also follows the file: the scratch
  terminal, a session reopened from Recently Closed, and the shell tab that keeps a window open when its profile's
  command fails at once. A change reaches the shells it starts after the change.

## Load it by hand

Use this when Witty can't inject, for example a shell started with other arguments. Add one line to your startup file.
Witty sets `WITTY_SHELL_INTEGRATION_DIR` in every shell it starts, and the line does nothing outside Witty.

bash, in `~/.bashrc`:

```sh
[ -n "${WITTY_SHELL_INTEGRATION_DIR-}" ] && source "$WITTY_SHELL_INTEGRATION_DIR/bash/witty.bash"
```

zsh, in `~/.zshrc`:

```sh
[ -n "${WITTY_SHELL_INTEGRATION_DIR-}" ] && source "$WITTY_SHELL_INTEGRATION_DIR/zsh/witty-integration.zsh"
```

fish, in `~/.config/fish/config.fish`:

```fish
set -q WITTY_SHELL_INTEGRATION_DIR; and source "$WITTY_SHELL_INTEGRATION_DIR/fish/fish/vendor_conf.d/witty-shell-integration.fish"
```

A script that was loaded already does nothing the second time.

## Recently Closed

When you leave an agent and close the terminal at the prompt or type `exit`, Witty remembers the agent and
its session name and ID when available. If you run another command first, that command takes its place.
For an ordinary shell, Witty can show the program name from the last finished command reported by its integration.
For example, `vim notes.txt` adds `vim` to the label. Witty skips arguments, assignments and complex program names.

When you reopen a shell with a known agent session and no running command to re-run, Witty asks whether to resume
the session. For Claude Code, you see `claude --resume=…` with the session ID. Choose **Run** to continue the
conversation or **Don't Run** to keep just the shell. A profile that starts a program still launches that program.

## Re-run

When Witty closes a terminal while a command is running, it records that command with the session. That is closing
the terminal or its tab, Quit and End Everything, or the scratch terminal ending with its workspace. An idle shell
records none. A shell that exits on its own records none either: it was last running whatever ended it, such as
`exit`. Witty never offers to re-run a finished command such as `git push` or `rm`.

A line you kept out of history is not reported, so it is never recorded: a leading space with bash's
`HISTCONTROL=ignorespace` (or `ignoreboth`) or zsh's `setopt hist_ignore_space`, and any line starting with a space in
fish.

Pick that session in Recently Closed. Witty asks first, and shows the whole command:

- **Reopen and Run** opens the session in its folder and types the command at the new shell's first prompt, once the
  shell's line editor is reading. Witty waits for the editor to turn on bracketed paste, or 2 seconds after the prompt if
  it never does, so a long command arrives whole and a multi-line command runs as one command line. If no prompt
  appears within 5 seconds, Witty doesn't type it and says so.
- **Just Reopen** opens the shell in the folder and runs nothing.
- **Cancel** does nothing.

The command a shell was running is also saved with its workspace's layout, so after a crash, a reboot or an upgrade
the restored terminal holds it behind the same question ([details](workspaces.md#after-a-crash-a-reboot-or-an-upgrade)).

Witty offers only commands that came from its own scripts. Every mark carries the terminal's nonce, which only the
scripts know. Once a terminal has sent one mark with its nonce, Witty ignores every mark without it: text that a program
merely prints (for example `cat` of a hostile file), a remote shell's own integration over `ssh`, and fish's own
built-in marks. Before that, or in a terminal whose shell runs no script, marks without the nonce update what Witty
knows about the terminal but are never offered. Without this check, a spoofed command would be one click from running.
Control characters other than newline and tab are removed from the command before it is typed, and a command over
16 KiB is dropped.

## Profiles

A profile is a named way to start a terminal: a command, a folder, extra environment, an icon, a shortcut. Profiles
appear in the tab bar's **▾** list, Tab › New Tab with Profile and the command palette. New windows start the default profile.

Witty has two built-in profiles:

| Name | Command | Icon |
|---|---|---|
| `Shell` | your shell | `>_` |
| `Claude Code here` | `claude` | `*` |

Write `[[profiles]]` in `~/.config/witty/config.toml`:

```toml
default_profile = "Logs"   # optional; the first profile by default

[[profiles]]
name = "Logs"                       # required, unique, 1 to 64 characters
command = ["tail", "-f", "app.log"] # optional; absent runs your shell
cwd = "~/project"                   # "current" (default), "~", "~/...", or an absolute path
env = { RUST_LOG = "debug" }        # extra environment variables
icon = "L"                          # optional, at most 4 characters
shortcut = "ctrl+shift+k"           # optional chord
agent = "claude-code"               # optional agent id: a-z, 0-9, _ and -, up to 64
```

- **A `[[profiles]]` list replaces the built-ins.** It does not merge with them. Copy the built-in you still want.
- `cwd = "current"` starts in the folder of the terminal that has the keyboard (the scratch terminal while it has it).
- A command starts through your shell as a login shell, so the `PATH` from your login files applies.
- `env` is applied before Witty's own variables, so a profile can't change the nonce or the integration variables.
- A shortcut may not be a bare Ctrl+letter, and may not clash with another profile or a Witty action.
- Without a shortcut of its own, the Nth of the first nine profiles opens with Ctrl+Shift+N (see
  [keyboard](keyboard.md#default-shortcuts)).
- A profile's `command` has at most 256 arguments and its `env` at most 256 variables. Each argument, variable name,
  value and `cwd` is at most 4096 bytes, and no text may hold a NUL character. Witty refuses a profile over these
  limits like any other invalid setting.
- A command that exits with an error within 2 seconds shows a notice. If it was the window's only terminal, the window
  stays open with a shell.
- A reopened session starts its profile again, in the session's last folder. If that profile no longer exists, it
  starts your shell and a notice says so.

## Known limits

- **bash login shells.** The injected login shell runs `/etc/bash.bashrc` twice on distributions such as Arch, and it
  isn't a true login shell, so `~/.bash_logout` doesn't run.
- **zsh `ZDOTDIR` in `/etc/zsh/zshenv`.** If the system file sets `ZDOTDIR`, zsh doesn't use Witty's folder and gets no
  integration.
- **zsh `precmd_functions`.** A `.zshrc` that assigns `precmd_functions=(...)` instead of appending removes the hook.
- **bash repeated commands.** Under `ignoredups` or `erasedups` a repeated command leaves the history number unchanged,
  so Witty takes it from the newest history entry when the line's first command begins that entry. It doesn't under
  `ignorespace` or `ignoreboth`, under `HISTIGNORE`, or with history off: there a repeat looks the same as a line kept
  out of history, so Witty records no command for it. A repeat that bash rewrites before Witty sees it (`echo hi >f`,
  an `if` line, a line starting with a space) isn't recorded either.
- **Bracketed paste off.** If your line editor never turns bracketed paste on (bash's `set enable-bracketed-paste
  off`), a re-run is typed 2 seconds after the prompt, and a multi-line command runs line by line.
- **Prompt frameworks.** Witty takes its history baseline after a shared-history `PROMPT_COMMAND` with
  bash-preexec 0.6 and 0.7. bash-preexec removes `ignorespace` from `HISTCONTROL` and changes `ignoreboth` to
  `ignoredups`, so a leading space alone no longer keeps a line out of history. Starship and powerlevel10k
  haven't been measured.
- **bash subshell-only lines.** A line that is only `( ... )` gets no marks.
