# Windows support, with agents in WSL2: design

Date: 2026-12-22
Status: Draft for owner review
Issue: #21 (and #435 for opening links)

Items marked **(call)** were settled by the writing session, not by the owner. Everything else the owner said or
picked, or is a fact about the repo. A claim about Windows, WSL or another product is a finding to verify in the phase
that relies on it (§10); nothing here has run on Windows yet.

## 1. Intent

Witty exists to make many coding agents easy to run and supervise. Today it does that on Linux only. This work brings
the same product to Windows, natively: the server, the windows, the tray and the installer are Windows programs, and
Linux stays unchanged for its users.

The owner runs agents on Windows in both ways people do: as Windows programs, and as Linux programs inside WSL2. An
agent in a WSL2 tab must be as visible as one in a PowerShell tab. That is what sets this apart from a plain port, and
it decides the largest piece of new design (§6).

## 2. Goals, non-goals, anti-goals

**Goals**
- Terminals for PowerShell, `cmd`, Git Bash and each WSL2 distribution, which keep running while no window is open.
- Agent status, titles, command lists, folder tracking, branch names and Git tabs, for native and WSL2 terminals.
- Tray icon, notifications, raising the right window, opening links.
- An installer for one user that needs no administrator rights, and an uninstaller.
- Windows 11 and Windows 10 22H2, x64, both tested. The owner is setting up a Windows 10 virtual machine.

**Non-goals**
- Terminals that outlive a server crash, and an upgrade that keeps them running. ADR-0037 rules both out for ConPTY.
  The owner accepted it: layouts restore, programs do not.
- WSL1. Its distributions are not offered as profiles.
- Agent status in a distribution entered by typing `wsl` in a PowerShell or `cmd` tab. Nothing of Witty's runs inside
  it, so it is an ordinary program there. The user guide says to open a WSL profile instead. An issue keeps the idea,
  filed when this design lands. **(call)**
- ARM64, the Microsoft Store and an automatic updater.
- macOS (#22).

**Anti-goals**
- A capability that is missing on Windows but looks present. ADR-0038 forbids stubs: a missing port is a compile error,
  and a feature that cannot work is absent from the UI, not greyed out without a reason.
- A Windows build that weakens the local security model (standards §1.5).
- A Linux regression, or Windows `#[cfg]` arms scattered through shared logic.

## 3. Constraints

- `witty-core` stays pure: no I/O, threads, OS calls or serde, and no `#[cfg]` by platform.
- OS calls and `unsafe` live in `witty-platform`, in a new `src/windows/` beside `src/unix/`.
- `scripts/check.sh` runs on the owner's Linux machine. It can lint Windows code but not link or run it, so each phase
  also needs a run on Windows (§9).
- Only the owner pushes. Windows CI therefore reports after a landing, never before it.
- Releases start unsigned. The owner will sign them later.

## 4. Approaches

**Chosen: a native port that shares the server, protocol and UI, plus a Linux helper inside each WSL2 distribution.**
The port fills the capabilities ADR-0038 lists. The helper runs Witty's existing Linux code where the agents are.
Cost: a second shipped program that must match the server's version, and folders that must say where they live.

**Rejected: run the Linux server in WSL and show it in a Windows window.** The quickest way to a first window. It
offers no native shells and makes WSL a requirement.

**Rejected: read WSL from Windows through `\\wsl.localhost`.** It needs no helper. It shows no Linux processes, so no
agent is detected without its hooks, and it runs transcript polling and Git over a file bridge that users report as
slow.

**Rejected: show WSL2 terminals through ConPTY.** ConPTY redraws what programs print, so shell marks, images and the
kitty keyboard protocol may be lost or changed on the way. The helper gives a Linux program a real Linux terminal
instead (§6.2).

**Rejected: one full Witty server per distribution.** Each would be complete, but the windows would have to merge
several servers into one set of workspaces, tabs and one tray.

## 5. The native port

### 5.1 Where a folder lives

Today a folder is a `String` with `/` separators, in the model, the protocol, the stores and about 35 non-test files.
On Windows the same window can hold `C:\src\app` and `/home/me/app` in a distribution.

- `witty-core` gains a **place**: this machine, or a WSL distribution, by its registration ID and its name. A folder is
  a place and a path. Two folders are the same only when both match, and distributions match by ID. A saved layout
  whose ID is gone uses a distribution of the same name; saved consent and Git trust do not, since a new
  distribution's settings and repositories are not the old one's. **(call)** Linux builds only ever produce "this
  machine".
- The place decides the path rules. A distribution's paths always follow Unix rules. This machine's rules are given to
  the model by the composition root, so `witty-core` needs no `#[cfg]`. **(call)**
- Every message and store that carries a folder carries its place. That is one `PROTO_VERSION` bump and one store
  version step with a migration that reads old records as "this machine". Do both once, in phase 1, on Linux too, so
  no later phase changes the format again. **(call)**
- Paths inside a Git repository keep `/` on every platform, because Git prints them that way. They are not folders in
  this sense and do not change.
- A tab that cannot reopen in its place (the distribution was removed, say) says so. It never falls back to a folder
  with the same path somewhere else.
- Windows paths compare without regard to case and keep the case they were given. Drive paths (`C:\x`, `C:/x`) and UNC
  paths are absolute. Drive paths in terminal text become links, as #21 asks.

### 5.2 Files, paths and locks

- Settings: `%APPDATA%\Witty\config.toml`. State and logs: `%LOCALAPPDATA%\Witty\`. Runtime files:
  `%LOCALAPPDATA%\Witty\run\`. **(call)**
- "Private" means an access list that names only the current user, SYSTEM and Administrators, with inheritance off,
  checked through the open handle with the owner. This takes the place of modes 0700 and 0600. **(call)**
- File identity is the volume and the file's ID. ReFS IDs are 128 bits wide, so today's `(u64, u64)` key grows.
- Replacing a file stays atomic for readers. Windows refuses to replace a file that another program holds open without
  delete sharing, so a short bounded retry applies, then the existing error path.

### 5.3 The local connection

- The server listens on named pipes whose names contain the user's SID. The first instance is created exclusively,
  remote clients are refused, and the access list names only the current user.
- Both ends check the other's user, as on Linux: the server from the client's token, the client from the server
  process's token. A pipe name someone else created first is refused.
- A pipe leaves no file behind, so the window cannot tell "the server exited" from "the server is being replaced". The
  server writes a marker file in the runtime folder when it starts listening and removes it on a clean exit.
  `ServerStart::IfSocketGone` reads the marker on Windows. **(call)**
- **Administrator windows** (owner: Witty must offer them, as other Windows terminals do). They have a server of their
  own, described in §5.9. The two never share a pipe, so no normal program can reach an administrator shell through
  Witty.
- Stopping an incompatible server (ADR-0015): the client opens the pipe server's process, checks that it is
  `witty-server.exe`, asks it to quit through a per-user named event, and ends it if it has not exited within the
  existing grace period.

### 5.4 Terminals

- ConPTY is another implementation of `witty-term`'s ports (ADR-0039). The server does not learn which one it has.
- `witty-platform` calls ConPTY through `windows-sys`, not `portable-pty`, which fixes the console's creation flags,
  panics on an unsupported Windows version, and cannot start a process inside a job. Linux keeps `portable-pty`.
- Each terminal's process starts in a job object. The job is used to **find** the terminal's processes, not to end
  them, so a program with its own window, such as an editor started from the shell, survives its tab. **(call)**
- `kill` closes the pseudoconsole, which asks every attached program to end, then ends the shell if it is still there
  after the existing 2 s. Closing can block until output is drained, so it never runs on the reader or router thread.
- A program's exit does not end the output pipe on Windows. The exit is seen by waiting on the process, then the
  remaining output is drained before `exited` is reported.
- `witty-vt` accepts win32-input-mode (`DECSET 9001`), and input is encoded that way while it is on. The console host
  is expected to turn it on itself at start, so for native terminals this is the usual encoding, not a rare one.
- Pause, handoff and keeper methods (`AdoptSpec`, `begin_pause` and the rest) stay Unix-only or keep their defaults.
- Whether to ship Microsoft's newer `conpty.dll` and `OpenConsole.exe` or rely on the system's is decided by the spike
  (§8, phase 0) on correctness of redraw, resize and image or OSC pass-through, on both Windows versions. If shipped,
  they load by absolute path from Witty's own folder only.

### 5.5 Processes

- The server is started detached, with no console window, and outside the starter's job where Windows allows it.
- There is no keeper on Windows. The windows do not warn that crash protection is off, because it was never on offer.
- `witty.exe` opens without a console window flashing. Background programs that Witty runs (`git`, `gh`, `glab`,
  `wsl.exe`) never show one either.
- Programs are found through `PATH` and `PATHEXT`, never in the current folder.

### 5.6 Shells and folder tracking

- Profiles are offered for PowerShell 7, Windows PowerShell, `cmd`, Git Bash and each WSL2 distribution, through a
  Windows `ProgramFinder`. Distributions that belong to other products (Docker Desktop's) are left out. Listing
  distributions must not start them. The default is PowerShell 7 if installed, else Windows PowerShell. **(call)**
- PowerShell gets an integration script under the contract in `witty-pty`'s module doc: nonce first, no visible change,
  the user's own prompt kept. It is passed on the command line and changes no profile file. An execution policy that
  blocks scripts must not break the shell: it then runs without integration.
- `cmd` can only report its folder, through `PROMPT`. It has no command marks. Git Bash uses the existing bash script.
- Windows gives no supported way to read another process's folder. Without integration a terminal's folder is the one
  it started in, and new tabs inherit that.
- **New tabs follow the tab you are in** (owner). New Tab and a split from a tab in a distribution open that
  distribution's login shell in the same folder, whatever the default profile is. From a Windows tab, or with no tab,
  New Tab and splits choose a profile as they do today. On Linux nothing changes.
- **Choosing a profile by name uses that profile's place.** A profile that starts in "This terminal's folder" gets the
  folder translated: `C:\src` is `/mnt/c/src` in a distribution, and `/home/me` in Ubuntu is
  `\\wsl.localhost\Ubuntu\home\me` for PowerShell. Where there is no translation, or the program cannot start there
  (`cmd` in a `\\` folder), it starts in its home folder. **(call)**

### 5.7 Native agents

- Windows has no foreground process group. The shell's direct child stands in for the group's leader, and that child's
  descendants for the group. The agent host already searches a whole group for the first process an adapter knows, so an
  agent keeps its status while it runs `git` or `node`. With shell marks, a child counts only while a command runs,
  and the newest direct child leads. Without marks (`cmd`), any direct child that uses the console counts. A program
  the terminal starts without a shell leads itself. **(call)**
- Reading another process's environment and open files is not offered; both ports default to "none". Adapters that use
  them must still work from hooks, titles and the default folders. The cost is a custom `CLAUDE_CONFIG_DIR` set only
  inside a shell, and Antigravity's lock files.
- A process is named by its ID and start time, since Windows reuses IDs quickly.
- Hooks are `witty-server.exe hook <adapter-id>` over a second named pipe. The Unix form is guarded by `sh -c` so that
  it does nothing outside Witty or after an uninstall. The Windows form must keep that promise in whichever shell each
  agent uses. Reports differ on whether Claude Code uses Git Bash or PowerShell there, and Codex has a Windows-only
  command field, so phase 5 starts by finding out for each agent and version, before any code.
- Consent rules (ADR-0019) are unchanged.

### 5.8 Desktop

- The tray helper keeps its ports. `TrayIcon` and `Notifier` gain Windows implementations; the D-Bus ones become
  Unix-only dependencies. A click on a notification raises the window that shows the terminal, as on Linux.
- Notifications need an application ID on a Start menu shortcut, which the installer creates. Run without the
  installer, Witty has the tray icon and no notifications, and says why once.
- Raising: Windows lets a program take the foreground only when the current foreground program permits it. The
  `WindowSession` for Windows passes that permission where today's code passes an activation token. A refused raise
  flashes the taskbar button. The toolkit's token source is not asked on Windows, so nothing waits 300 ms (#448).
- Links open through a Windows `Desktop`, with ADR-0036's guards mapped as #435 lists. An executable type, by its
  extension or `PATHEXT`, never reaches the opener.

### 5.9 Administrator windows

- **Opening one:** "Run as administrator" on Witty's shortcut, or **New Administrator Window** in the File menu and the
  command palette, which shows the Windows permission prompt. Declining the prompt changes nothing. **(call)**
- **A second server.** An elevated window uses an elevated server, started on first use, beside the normal one. Each has
  its own pipes, runtime folder, locks, layouts and other state. Both read the same settings file. **(call)**
- **Who may connect.** The elevated server's pipes and its hook pipe refuse any program that is not elevated, by their
  integrity label as well as their access list, and its state folder is writable only by administrators. An elevated
  window also checks that the server it reached is elevated, so a normal program cannot pose as it.
- **What it looks like.** The window title and the tab bar say Administrator. The elevated server has its own tray icon,
  marked the same way. Tabs do not move between administrator and normal windows. **(call)**
- **Known limit.** The settings file can be changed by the user's normal programs, and it can name the shell an
  administrator window starts. Keeping a second settings file for administrators would close that and surprise people
  whose settings then differ. The user guide states the limit. **(call)**
- When the permission prompt is answered with another account, the window belongs to that account and has that account's
  settings and server.
- An account whose every program is elevated (User Account Control off) has one server, and no Administrator marking.
- A profile that always opens elevated is not included; an issue keeps it, filed when this design lands. **(call)**

## 6. WSL2

### 6.1 The helper

`witty-wsl` is a small Linux program, built static for x64, that the Windows installer carries. It is a composition
root like the other apps, and it contains `witty-agents`, `witty-context`, `witty-git` and `witty-hosting` as they are
on Linux.

- **One per distribution.** The server starts it with `wsl.exe` when that distribution's first terminal or Git tab
  opens and ends it when the last one closes, so WSL can shut the distribution down. It exits when its input closes, so
  a dead server leaves nothing running.
- **Witty starts a distribution only for something the user opens or looks at.** Listing profiles never does. A
  restored terminal or Git tab in a distribution starts when its workspace is first shown, not when the server starts.
  **(call)**
- **The first terminal waits for the helper**, showing that the distribution is starting, for at most 15 s. After that
  it opens as a plain shell, as below. **(call)**
- **It talks over its input and output**, in length-prefixed postcard messages, under the same rules as the main
  protocol: every size capped, a version in the first message, no log text on the same stream. The messages live in
  `witty-protocol`. It opens no network port.
- **Installing it.** On first use, and after each Witty upgrade, the server writes the program through `wsl.exe` into
  `~/.local/share/witty/helper/witty-wsl` in the distribution, privately and by rename, then checks its version. The
  path holds no version, so hooks that name it survive an upgrade and nobody is asked for consent again. Linux keeps a
  replaced program's old file for the processes still running it. **(call)** The user guide names the folder, since
  uninstalling Witty does not start distributions to clean up.
- **When it fails** (home folder read-only, `noexec`, version mismatch), the terminal still opens as a plain
  `wsl.exe` shell through ConPTY, and Witty says once per distribution that agent status is off there and why.
- **When it dies**, terminals keep running, because each has its own process (§6.2). It is started again within a
  bounded budget, as the tray helper is.

### 6.2 Terminals

- Each WSL2 terminal has its own `wsl.exe`, which starts the helper program in a "terminal" role. That process opens a
  Linux pseudo-terminal, starts the user's login shell in it with the existing bash, zsh or fish integration, and
  carries output, input and size changes over its own input and output. On the Windows side this is another
  implementation of `witty-term`'s ports. ConPTY is not involved, so a WSL2 tab has the terminal features a Linux tab
  has. **(call;** the spike must confirm that `wsl.exe` carries the bytes unchanged and fast enough. If it does not,
  the fallback is `wsl.exe` in a ConPTY, and the features lost are brought to the owner.**)**
- The terminal process reports its shell to the distribution's helper. No variable has to cross through `WSLENV`.
- A slow window must not make memory grow: the terminal process stops reading the pseudo-terminal while its output is
  not taken, so the program waits, as on Linux.
- The foreground program and the shell's folder inside the distribution come from the helper, which reads `/proc` as on
  Linux. The server keeps the last value, so the ports that promise to be cheap stay cheap.
- An OSC 7 folder counts when its host is the distribution's own host name, which the helper reports.

### 6.3 Agents

- The helper runs the agent host. The server sees one `AgentService` that sends each terminal's commands to the host
  of its place.
- Hooks inside a distribution use today's `sh` form, with the helper as the program and a private socket in the
  distribution. A distribution may have no `XDG_RUNTIME_DIR`; the helper then makes a private folder of its own, with
  the same ownership checks. A normal and an elevated server each have their own helper and socket there.
- Launch plans and resume commands must be answered on the router thread without waiting. The helper sends the facts
  they need (its own path, the agents' folders) when it connects, and the server builds them from those.
- Agent profiles for a distribution (Claude Code in Ubuntu, say) are found by its helper once it runs, and remembered,
  so the profile list never starts a distribution. **(call)**
- Consent is asked **per distribution**, because each has its own agent settings. The dialog names the distribution.

### 6.4 Git and files

- Branch names, Git tabs and GitHub or GitLab actions for a folder in a distribution run there, with that
  distribution's `git`, `gh`, `glab` and credentials. Trust grants and settings are remembered per place.
- Links and previews of files in a distribution are read by the window through `\\wsl.localhost\<name>\`, with the
  same deadlines as other file checks, and open in the Windows default program under §5.8's guards.

## 7. Release

- An installer for the current user under `%LOCALAPPDATA%\Programs\Witty\`, with Start menu entry, optional `PATH`
  entry and uninstaller. Uninstalling keeps settings and sessions. Inno Setup builds it. **(call)**
- A running `.exe` cannot be replaced. If the server is running, the installer says how many terminals will end and
  asks. A silent install with a running server stops with an error instead of ending work. The installer is not
  elevated, so it cannot end an administrator server: it asks the user to choose Quit and End Everything in an
  administrator window, and waits.
- The build uses the MSVC target with the C runtime linked in. The Linux helper is built by the existing Linux
  packaging, pinned to the same commit.
- Signing is one separate step between building and publishing, over the programs and the installer. It is skipped
  until the owner has a certificate. The download page and the user guide explain the SmartScreen warning until then,
  and publish the checksum.
- Licence notices cover the crates of all shipped programs, and `OpenConsole.exe` if it ships.
- User guides gain Windows installation, a WSL2 page and notes where behaviour differs. The site offers the Windows
  download and says plainly that a server crash or an upgrade ends terminals there.

## 8. Phases

Each phase gets its own plan and session, and lands before the next starts.

0. **Spike**, thrown away. On Windows: ConPTY with the system's host and with Microsoft's newer one, a pipe limited to
   the current user, an egui window, and a static Linux program that carries a pseudo-terminal through `wsl.exe`
   (exact bytes, a flood, typing delay). It reports findings, and answers the open points in §5.4, §6.1 and §6.2.
1. **Platform base.** §5.1 to §5.3. `witty-config`, `witty-persist`, `witty-preview`, `witty-git`, `witty-hosting` and
   `witty-context` compile and their tests pass on Windows; they join `check.sh`'s Windows lint. Windows CI starts.
2. **Terminals.** §5.4.
3. **First usable window.** §5.5 and §5.9: server, client and one shell, normal and administrator. The owner can use it
   from here.
4. **Shells.** §5.6 for the native shells, and drive-letter links.
5. **Native agents.** §5.7.
6. **WSL2 terminals and agents.** §6.1 to §6.3, the WSL2 profiles and new-tab rules of §5.6, and branch names from
   §6.4.
7. **WSL2 Git tabs, links and previews.** The rest of §6.4. **(call:** split from phase 6 for size.**)**
8. **Desktop.** §5.8, closing #435's Windows half.
9. **Release.** §7.

New ADRs, numbered when they land: places and paths; Windows IPC and file security; ConPTY; finding the foreground on
Windows; the WSL2 helper; the Windows download. Each phase also removes what it settles from #21.

## 9. How it is checked

- The Linux gate stays green in every phase, and `check.sh`'s Windows lint grows with each crate that compiles.
- **Windows runs go over SSH** (owner). The session on the Linux machine copies its branch with Git over SSH to a clone
  on the Windows machine, never through GitHub, then builds and tests there. The owner sets up SSH, Rust and the MSVC
  build tools once; phase 0 writes down the steps, with no host names or addresses in the repo.
- Before each landing, the phase's tests run on Windows 11 and on the Windows 10 machine, with a WSL2 distribution
  installed from phase 6 (phase 0 needs one too). The session records counts, the Windows version and what was not run.
- A program started over SSH has no desktop. Checks of windows, the tray, notifications and raising are made in the
  machine's own desktop session, by the owner or by an agent running there.
- After the owner pushes, Windows CI runs the tests of every ported crate. CI has no desktop to look at and may lack
  WSL2, so window, tray, notification and WSL2 checks stay on the owner's machine.
- Tests that must exist and be seen failing once: a new tab or split from a distribution's tab stays in it; a second
  user, or a pipe squatted by another process, is refused; a normal program cannot connect to the elevated server or
  pose as it; a folder in one place never matches the same path in another; a killed helper leaves its terminals
  running; an old store and an old layout load unchanged.
- Speed on Windows is NOT MEASURED until a performance plan covers it, and no page claims it.

## 10. Left to the builder

- Verify first, in the phase that uses it: ConPTY's behaviour on Windows 10 22H2, how each agent runs hooks on
  Windows, how `wsl.exe` prints its list, and whether `wsl.exe` passes binary data unchanged.
- Module layout inside `src/windows/`, message shapes, timeouts, and wording of notices.
- New direct dependencies beyond `windows-sys` go to the owner first. The likely one is `windows`, already in the
  lockfile, for notifications.
