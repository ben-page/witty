# 0055. The upgrade as built

- Status: Accepted; revised 2026-12-13 (#517, #515, #510, #516, #520, #523); revised 2026-12-15 (#577, #580, #661, #646, #644, #660, #669, #604, #671, #674, #647, #658); revised 2026-12-16 (#185, #412); revised 2026-12-17 (#695, #703); revised 2026-12-30 and 2026-12-31 (#136); revised 2026-12-31 (#854)
- Date: 2026-12-13
- Deciders: owner, Claude session

## Context
ADR-0037 decided that "Upgrade…" hands an older server's terminals, screens and workspaces to a newer build's server,
with fallback steps instead of failure, and ADR-0034 decided the saved layout file. Building the upgrade (#373)
settled what ADR-0037 left open (how the servers meet, what a relaunch carries, every wait's bound, what a failure
after the commit leaves) and changed the layout file so that ids survive a restore.

## Decision
This supersedes, in ADR-0037: "The new server connects to the old server's handoff socket" (the keeper pairs them);
"with the new client's path, the window's workspace, active tab and focused terminal, and the clipboard text the
window owns" (a relaunch names the workspace alone, and carries the clipboard but not the primary selection); "On any
failure before the commit, the new server exits; the old server resumes and its windows drop the overlay. Nothing is
lost." (the commit has two sides, below); fallback step 3's "(the screens unreadable, or the old server gone after a
crash)" (as shipped, below); and the list of cross-version contracts in its Consequences (it gains the relaunch and
the starter). In ADR-0034 it supersedes the format's "`{"version":1,"workspaces":[…]}`" (now version 4), and adds to
what is saved each workspace's, tab's and terminal's id, which every restore keeps.

### How the servers meet
- **The keeper pairs them; nothing listens for a handoff.** The new server sends the keeper `TakeOver` with the new
  client's path. The keeper makes a `SOCK_SEQPACKET` socketpair and gives one end to the old server
  (`HandoffRequested`, with that path) and one to the new (`HandoffChannel`, naming the old server's pid, which the
  new server echoes in `TakeTerminals`). One upgrade runs at a time: a second `TakeOver` is answered `Busy`, and a
  repeat from the upgrade's own new server is ignored. The keeper knows every server by its pid and start sequence
  (`ServerId`), never its pid alone: a server started later with the old one's pid takes nothing from the upgrade and
  is given nothing back.
  An upgrade whose old server the keeper cannot ask (not connected, or no socketpair) is cancelled: both servers hear
  `TakeOverDone { ok: false }`, and neither is retired.
- **The new server installs its shell integration scripts only once it holds the server (#520).** The scripts live
  in the runtime folder, which both builds share, and the old server's shells load them from there. Taking over, the
  new server's takeover thread installs them after `Released`, once the listeners are its own, and before it reports
  them to the router, so before any shell of its own starts; starting as a plain server (nothing to take over from),
  once its locks are taken; answered `Busy`, never. An upgrade that aborts leaves the old build's scripts under the
  old server's shells.
- **The messages between agents go through their file, and the control socket is not handed over (#136).** The old
  server answers agents' calls until the upgrade begins and refuses them while it runs, but for a user's No, which still
  stops the two agents: the user is not to be asked twice. A Yes is refused, for it can be asked for again. On `Ready`
  its takeover thread closes the control socket, which removes the file and ends every waiting connection. The router
  then ends the open questions, and a notice whose command has not reported yet waits to be given again, since that
  command ends with this server: an agent may be told twice. It saves the messages whole, also when nothing changed,
  because an earlier save may have failed, and waits for that save before `Released`. The new server read the messages
  when it started, perhaps long before. After `Released` its takeover thread reads them again, and the router matches
  them with the terminals it took over before it binds the control socket. The old server's last save names the process
  that made it (`handed_over_by`, its pid and start time), which no other save does and only the new server looks at. If
  the file does not name the server it took over from, the last save failed, took longer than `MESSAGES_WAIT` or was
  never made. The new server then goes on with that older copy, or with what it read at its start if the file cannot be
  read in time, and every two agents ask the user before their next message, for a No may be missing there. A file that
  was not used is set aside before the new server's first save, and the user is told where it is (#814). No file, or one
  with nothing in it, means no messages, and nobody is asked. A click of the user's that waited for the upgrade to end
  and keeps agents from exchanging messages (Stop, Off, Discard, Never) is carried out before the last save; one that
  allows more is dropped, as every other held command. `Released` says nothing of this, since its form is frozen.
  Waiting agents connect again, and a tool's call tries again for 5 s, also on `not_seen`, the answer until the agent
  host has found the agent in the caller's terminal. An upgrade that aborts after the socket was closed has the old
  server's takeover thread open it again. Where it does not open, here or as a server starts, a thread tries it again
  after 250 ms, then after twice the wait each time, up to a minute, until it opens or an upgrade needs it let go of.
  The Messages page says so meanwhile at each agent (#816).
- **Upgrade… is offered only for a server the keeper lists with a takeover version** (`ServerInfo`, which a server
  sends once it knows whether it can hand itself over: as it starts serving, or, as an upgrade's new server, once it
  took over); for any other the banner keeps Restart Now… (ADR-0015).
- **A server that cannot hand over everything says so, and refuses at once.** A server without its hook socket,
  the state lock or a layout codec, the checks it makes before an upgrade, says takeover version 0 in `ServerInfo`,
  so a newer window offers Restart Now… for it, and the keeper never pairs it with a new server. One whose
  descriptor copies fail when asked tells its windows `UpgradeAborted`, sends the new server `Abort` with the reason
  and drops the channel, as for every refusal before the takeover thread runs. It can do so before the new server sends
  `Hello`, which then fails: the new server reads the `Abort` all the same and prints the reason (#820). It aborts
  (step 4), and the new window offers End Old Terminals… (Restart Now…'s stop and start, after a confirmation listing
  the terminals) and Keep Old Build.
- **Input typed or pasted that a terminal took before the upgrade began is never cut off; what reaches the old server
  once it has begun is held, replayed after an abort and dropped on success (#510), but for clicks that keep agents from
  exchanging messages (#136).** The old server first tells every window `Upgrading`, so each shows the overlay while it
  waits, and writes the mouse releases owed for presses already lost. It then waits for every terminal's writer to have
  written the input it holds (`TerminalIo::input_waiting`), pauses the readers, and waits for the writers again, for
  anything queued while a reader parked; both waits share one deadline. Waiting before the pause lets a program that
  blocks on writing its echo, as a line editor does, read what it was sent while its output is still read. A terminal
  still holding input at the deadline aborts the upgrade, since what waits in a writer would be lost when the old server
  exits.
- **A scroll or a resize still waiting for its terminal as the upgrade begins is held, not waited for (#412).** These
  run on the session of the window that asked, under the terminal's lock. Once the readers are paused, and before any
  screen is read, the old server has every one that has not run wait where it is, first in its window's session; one
  that runs at that moment has the lock until it is done, so the screen is read after it. So no screen is sent that the
  old server changes afterwards, and a window that reads nothing, whose session may never get to its scrolls and
  resizes, does not hold up the upgrade. After an abort they run first, then the window's held commands. On success
  they go with the window, which sends its size to the new server. Cost: a scroll that waited at a success is lost.
- **While the upgrade runs, the old server holds what arrives and serves none of it (#510).** Every window command
  but `Detach` is held in arrival order: input, queries, sizes, focus reports, seen marks and layout commands alike,
  since what a window sent before its overlay appeared is what a served window would have done. A `Sync` waits behind
  its window's held commands (with none, it is answered). A window that leaves takes its held commands with it. Past
  `HELD_COMMANDS` (64) commands or `MAX_PASTE` bytes of text (`Text`, `Paste`, `PasteRaw`) for one window, the rest
  of that window's are dropped, logged once: a window covers itself within a frame of reading `Upgrading`, so the gap
  holds a handful of commands or one paste. A terminal's exit is held too: the terminal stays listed, so the terminals
  the new server takes stay whole, and nothing asks for a shell in its place or queues a Recently closed save, so none
  is written after `Released`; `Router::apply` still refuses any start as a guard, and drops it without a session,
  except that one reopened from Recently closed, or restored, puts its session back there (#647).
  An orphan the keeper hands over meanwhile (a crashed server's terminal that came after the start-up wait) is held
  with its descriptors, neither taken over nor closed (#604).
- **After an abort the old server serves what it held, in order; on success it drops it (#510).** The scrolls and
  resizes that waited may run again (#412), the readers resume and the saver goes on, the held exits are applied, each
  as of the moment it came (a launched command that failed at once is judged by when it ended, ADR-0052), the held
  orphans are taken over (the keeper counts them as this server's and would not hand them over again), then the held
  commands are replayed in arrival order, each in a turn of its own (a panic is blamed as for a command that just came)
  before the router reads its inbox again; then every window is told `UpgradeAborted`, the windows that waited attach,
  the tabs that waited are placed (the placement and mouse-release timers wait for the replay to end), and the commands
  those windows sent while waiting follow. Cost: a layout command made in that instant (a new tab, a close) runs a few
  seconds late. On `Ready` the held commands, exits and orphans are dropped: the windows relaunch, the new server closes
  a program the old one reaped, from its pidfd, and it took each orphan from the keeper with the old server's other
  terminals (into "Recovered", since no layout names it). A stop during the upgrade applies the held exits while no
  terminal may start (no shell is kept open in place of a launched command that failed at once), closes the held orphans
  in the keeper, and drops the held commands, the waiting windows and the waiting tabs, so it writes nothing and starts
  nothing on its way out; it records no session for a terminal it refused, and the layouts saved stay those saved as the
  upgrade began, since an exit came since (ADR-0034).
- **Keep the old windows' work visible after an abort (#695).** An old window can no longer open another window.
  Before applying held exits or replaying commands, the server marks the windows it serves. It also marks them when
  it refuses an upgrade before the handoff. Windows waiting to attach do not inherit the mark. The server refuses
  moves from a marked window and switches that would detach its workspace, including switches requested by the tray.
  A visible workspace can still be raised or swapped, and an empty window can still take a workspace. The server
  checks where a terminal is when a delayed activation token arrives, even after the Overview closed.
  For a new or reopened tab whose repo would take it out of sight (ADR-0028 D6), the server uses the original
  workspace and tells the window why. If the original workspace is no longer visible, the server starts nothing
  there. The window closing during the upgrade or after an abort cancels its outstanding placements. A refused
  reopen leaves the session in Recently Closed.
- **A mouse release owed for a press lost during an upgrade is written after an abort, never after a success (#510).**
  Written after the writers' wait, it could still wait in a writer when the old server exits. Cost: a program may see
  a press without its release when a window closes mid-press during a successful upgrade, as when a window is
  relaunched mid-press.
- **A re-run still waiting to be typed refuses the upgrade (#510).** No re-run is typed while an upgrade runs; one
  pending when the keeper asks refuses it before any window is told `Upgrading` ("terminal N has a command still to
  type; try again in a moment"), as input a program has not read does. The old server exits on success without
  carrying it, and carrying it needs the versioned state part (a `TAKEOVER_PROTO` bump, so every upgrade between
  builds would fall to step 3). A re-run waits at most `rerun_prompt` (5 s) plus `editor_fallback` (2 s), so a
  retry soon after works.

### Windows return through the layout
- **Every saved id is kept, in every restore.** Saved workspaces, tabs and terminals keep their ids (`Model::restore`),
  unless an id is 0, at or past the id limit, live, or repeated; every id issued afterwards is past the largest kept.
- **A relaunch names the workspace alone**: `--attach-workspace <id>` for a window that showed one, `--overview` for
  one that showed only the Overview. The active tab and focused terminal come from the layout.
- **The window that chose Upgrade… re-runs its launch request (#516).** The layout records which workspaces were
  shown (`shown`). After an upgrade that kept the layout, the new server holds a `Default` attach (`REATTACH_WAIT`
  30 s) until every shown workspace is re-attached by its relaunched window, then runs it (a launch's handoff that only
  raises waits too, and then looks again for a window to raise, ADR-0031); `NewWorkspace`, `Overview` and `Tray`
  attaches never wait, and nothing waits after a plain start, a crash restore or an upgrade that lost the layout. At
  the bound a waiting attach that carries a launch opens as a new workspace with that launch, and one without attaches
  as an Overview observer and is sent `OverviewRequest(Show)`. The window keeps what it was
  launched to attach (`LaunchRequest`: the attach, the launch and the Overview request) and connects with it once
  after `TakeOver::Done` (never starting a server) or after Restart Now… or End Old Terminals… (starting one if none
  answers); later reconnects attach `Default`, as every one does once a connection was welcomed (the window then
  attached as it was launched, so Restart Now… never runs the launch twice). After a failure it reconnects as a launch
  does.
- **A busy upgrade is retried by the user (#516).** `Busy` offers "Try Again", which connects again; the user decides
  when. No change, decided.
- **A window that attached while the upgrade ran is relaunched too (#510, #580).** It waited unanswered, so it is
  relaunched as the launch it asked for, in flags every later client parses; with the layout kept:
  - a new workspace (`NewWorkspace`, or a handoff asking for one): `--new-workspace`, with `--cwd-from <terminal>` when
    it names a non-zero terminal, `--profile <name>` when its launch has a profile and `--name <name>` when its name
    is not blank;
  - workspace `id` (`Workspace`, or a handoff asking for it): `--attach-workspace <id>`;
  - a plain attach, or a handoff that only raised: no target flag, so it attaches plain on the new server, where the
    reattach hold waits for it (only plain attaches wait);
  - the Overview: `--overview`;
  - `--overview` for what no flag expresses: a launch that names a program but no profile, or workspace id 0, which
    the client refuses.

  A value follows its flag whatever it looks like (the client reads the next argument as the value). A tray helper
  that waited is cut. Cost: a launch of a program with no profile opens the Overview, not the program; a relaunched
  client never hands off, so in single window mode a launch handed off during the upgrade comes back as a second
  window (#644, accepted by the owner: a relaunched client that handed off again would need a relaunch flag every
  later client must parse, for a launch made within the few seconds an upgrade takes, so no flag is added; ADR-0031); a
  profile renamed between the builds opens the default profile, with a warning.
- **Without the layout, one window reopens on the Overview and the others close (#516).** When the new server did not
  keep the layout (`Ready.kept_layout` false: the old workspace ids do not hold there), exactly one window, a window
  that waited included, is sent `Relaunch` with `--overview`: the one that reported focus most recently, else the one
  with the lowest id. It is where the user was, and its relaunch takes the activation token, so it comes back in front;
  cost if wrong, the Overview reopens on another monitor or desktop workspace than the user expects. Every other window
  is sent `WindowClosed`, no `Relaunch`, and closes as any window the server closes: under the overlay it starts no
  server, opens no window, asks nothing and carries no text. Not a new relaunch argument that closes: the old server and
  its windows are the same build, so the close depends on no cross-build contract, and no window execs the new build
  only to exit. Cost: text copied last in a window that closes leaves the clipboard with it; only the survivor carries
  its own.
- **The windows relaunch as the client beside the new server, never one from `PATH`**, which could be the older
  build: without one the starter asks the keeper nothing and exits 1, and a `--take-over` server sends no `TakeOver`
  (it starts as a plain server, which exits while an older one runs).
- **The old server stops listening before it sends `Relaunch`**, keeping its socket files, so a window relaunched at
  once waits in the socket's queue for the new server and is never answered by the old build.
- **A relaunched window starts no server** (`ServerStart::Never`) and waits for one up to `AWAIT_SERVER` (20 s).
- **The clipboard text a window set is carried only while the clipboard still holds it.** The window reads it back
  through the toolkit within `CLIPBOARD_READ_WAIT` (300 ms, `TOKEN_WAIT`), which a window that is not drawn (minimized,
  say) never gets an answer to. So just before the `exec` its link worker asks the compositor, where that offers
  `ext_data_control_manager_v1`, which needs neither a drawn window nor the focus; that answer counts, and the
  toolkit's only without one. No answer carries nothing. The `exec` closes the connection that owned the clipboard, so
  it is empty then, and the new client puts the text back at start, before it has a window, only if it is still empty:
  what another program copied since stays. Elsewhere the new window sets the text in its first drawn frame, as on X11;
  a Wayland compositor without the protocol ignores that from a window with no focus yet. mutter is one, and keeps a
  copied text itself when its owner goes. Cost: a text another program sets and clears again between the last check and
  the new client's start, well under a second, goes unseen, and ours comes back. The primary selection is not carried:
  egui cannot read it back. A read given up may still be answered, as a paste: the window drops the next paste for up
  to `UPGRADING_WAIT` from the read, so if the relaunch then fails and the window stays, one paste the user makes in
  that time is dropped.
- **A relaunched window keeps the old server's pid as its peer credential.** It connected while the socket still
  named the old server; the new server calls `listen` again once released (`claim_listener`), so every later
  connection names it. Harmless: the window pins its server through a pidfd, which never reaches a reused pid, and it
  is the same build as the server it reaches, so neither Upgrade… nor Restart Now… is ever offered to it.

### The fallback steps as shipped
1. **Full:** `Welcome`, and the layout decodes (`LayoutCodec`): restored with every id, each terminal with its screen.
   `kept_layout` is true when every saved workspace kept its id (none missing or repeated) and, with terminals, the
   layout placed at least one.
2. **No layout:** the layout bytes are `Newer` or `Corrupt`, or the server reads no layout as bytes: every terminal,
   with its screen, is a tab of a detached workspace "Recovered"; `kept_layout` is false.
3. **Processes only:** the old server speaks another `TAKEOVER_PROTO` (`Refused`) and sends no state: the layout comes
   from disk (saved as the upgrade began), else "Recovered"; the screens start blank and each program gets `SIGWINCH`.
   After `Released` the new server waits for the old process to exit, then takes the locks and binds the sockets
   itself.
4. **Nothing:** a terminal the old server sent a screen for that the keeper did not hand over, a list of terminals the
   keeper did not finish (it leaves the list unfinished when it cannot copy a terminal's descriptors), a terminal that
   cannot be built or placed, the restore panicking, a bound passing, the old server's `Abort`, a stop before
   `Released`, or any failure before `Released`. Before `Ready` the old server is told `Abort` and serves on, its
   windows warned (ADR-0037, "Nothing runs unseen"); after the new server's go-ahead for `Ready` no `Abort` is said, but
   the channel is shut down in every stage, so the old server's read ends at once.
   The new server tells the keeper (`TakeOverResult { ok: false }`) and exits 1 without dropping a terminal handle.

A program the old server had already reaped is closed in the keeper, from its pidfd, once the new server resumes it.

### A server failing mid-upgrade
- **The old server crashing before `Ready`:** the keeper gives its terminals to the waiting new server and restarts
  nothing; the new server, its channel closed, aborts, and its exit has the keeper restart its command, which starts
  plain (no server to take over from) and takes the terminals as after a crash. The old server closing the channel after
  `Ready` without a word counts as its `Released` if its process exits within `OLD_EXIT_WAIT`.
- **The old server stopping, or aborting, before it handled `Ready`:** it says `Abort { reason }` before it shuts the
  channel down, so the new server, `Ready` said or not, gives up instead of taking the closed channel and the old
  process's exit for a lost `Released` (#671). The send never waits: on a full channel it is skipped, since the new
  server has then not read the state part to its end and has not said `Ready`. An old server that aborted serves on
  with its terminals; one that stopped ends them, and the keeper lets go of any it had moved to the new server.
- **The old server closing a terminal the new one has been given** (its program ended, its tab was closed after an
  abort, it refused a late orphan, or it is stopping, each before the keeper hears of the failure): the keeper notes the
  close and lets go of nothing yet. If the upgrade works, the new server keeps the terminal and closes it itself. If it
  fails, in whichever way, the keeper lets go of it instead of giving it back or leaving it with the new server, whether
  the old server still runs or not, and starts no server for it (#674). A close by any other server of a terminal it
  does not own stays ignored.
- **The new server failing after `Ready`** (no `Released` within its bound, a stop before `Released`, or a listener it
  cannot start):
  the old server cannot serve on, since it relaunches its windows and exits on `Ready`. The keeper, told
  `TakeOverResult { ok: false }`, gives the moved terminals back to the old server while it still runs; if the old
  server had exited first, they stay with the new one. Either way it restarts nothing while one of the two runs: the
  exit of the last restarts that server's own start command, so the new server's when the old one exits first, and the
  old one's when the new one does (by its path, so a build installed over the old one's file is what runs). It starts
  plain, with no server to take over from.
- **A stop after `Released`** (`SIGTERM` while the new server binds): kept until listening starts, within binding's own
  bounds (`OLD_EXIT_WAIT`, then one `LOCK_WAIT`); the takeover completes (`TakeOverResult { ok: true }`), then the
  server stops as any server does (`end_for_restart`: layouts saved, every terminal ended). A second `SIGTERM` exits at
  once, as for any server; a bind that fails still aborts.
- Wherever the keeper restarts a server here, that server takes the terminals as after a crash (ADR-0037's
  processes-only step): the programs survive, their screens do not, and the workspaces come from the layout saved as the
  upgrade began. A stop of the old server restarts none, and its programs end.
- **The new server hung past `TAKEOVER_BOUND`** (it outlived every bound of its own): the keeper fails the upgrade as
  if told `TakeOverResult { ok: false }`, its starter hears so, and the keeper sends the new server `SIGKILL`; its
  exit is then that of any failed new server.

### Every bound
- Old server: `PAUSE_WAIT` 2 s for every writer to have written its input, one deadline for them all shared by the
  wait before the pause and the wait after it, and every reader asked to park at once, then each waited for on the
  router's thread until `PAUSE_WAIT` past that deadline (at least `PAUSE_WAIT` each), so the slowest bounds the wait
  and no thread is started; the wait after the pause takes one last look a `WRITER_POLL` (10 ms) past the writers'
  deadline: the turn that begins an upgrade blocks the router at most twice `PAUSE_WAIT` and one `WRITER_POLL`, every
  window already showing the overlay (#510); no wait for the scrolls and resizes that still wait for their terminal,
  which are held (#412); at most `HELD_COMMANDS` 64 commands and `MAX_PASTE` 10 MiB of text held per
  window while it runs (#510);
  `TAKEOVER_STATE_WAIT` 10 s (`Intervals::takeover_wait`) from the request to the state sent, then again to `Ready`;
  `STORE_WAIT` 5 s for its save before it answers `Hello`; at `Ready`, 1 s for the control socket's connections to
  end, 1 s each for the listener's and the hook socket's accept threads to end (`ACCEPT_STOP_WAIT`, `HOOK_STOP_WAIT`),
  then, side by side, `RELAUNCH_FLUSH` 2 s (`Intervals::relaunch_flush`) for the windows to read `Relaunch` and
  `MESSAGES_WAIT` 3 s for the messages to be saved, and `RELEASED_WAIT` 1 s to send `Released`: 7 s at most, inside the
  new server's `TAKEOVER_STATE_WAIT` 10 s from `Ready` to `Released`, with room for a router that is late.
- New server: `TAKE_OVER_WAIT` 2 s for the keeper's answer to `TakeOver` (none: a plain start); `TAKEOVER_STATE_WAIT` 10
  s from its start to the state and terminals received, then again from `Ready` to `Released`; `ORPHANS_WAIT` 2 s for
  the keeper's list of terminals; `STORE_WAIT` 5 s for the layout from disk (step 3); `OLD_EXIT_WAIT` 5 s for the old
  process to exit; `STORE_WAIT` 5 s for the messages between agents; `LOCK_WAIT` 10 s (`STORE_WAIT` + 5 s), one deadline
  for the server lock, the state lock, the server socket and the hook socket, taken in that order, each tried again
  every `HELD_RETRY` 20 ms while it is held and at least once even when an earlier one used the time up (#646). A child
  the old server forked holds copies of all four until its `exec`, so a socket that answers does not end the wait. Still
  held at the deadline, the hook socket is done without and any other fails the upgrade. Accepted: a second server on
  the same state folder is refused only at that deadline, during an upgrade alone; a plain start is refused at once. At
  most `MAX_LAYOUT_BYTES` 64 MiB of layout and `MAX_SCREEN_BYTES` 128 MiB per screen; each chunk `TAKEOVER_CHUNK` 60
  KiB; an abort reason or build text `TAKEOVER_TEXT` 256 bytes; `Listeners` carries `TAKEOVER_MAX_FDS` 4 descriptors.
- Starter: `DAEMON_WAIT` 2 s for the keeper and `Started`, then `TAKE_OVER_WAIT` 60 s for the upgrade's end.
- Keeper: `TAKEOVER_BOUND` 60 s from `TakeOver` to the upgrade's end, the starter's `TAKE_OVER_WAIT`: past the new
  server's own bounds from `TakeOver` to listening, end to end (`TAKE_OVER_WAIT` 2 s, `TAKEOVER_STATE_WAIT` 10 s,
  `ORPHANS_WAIT` 2 s, `STORE_WAIT` 5 s, `TAKEOVER_STATE_WAIT` 10 s, `OLD_EXIT_WAIT` 5 s, `LOCK_WAIT` 10 s,
  `STORE_WAIT` 5 s: 49 s), and the starter has reported a failure by then. At the bound the upgrade fails and the new
  server is killed; one merely slowed past it (a hung disk) is killed too, and its terminals are recovered as after a
  crash.
- Windows: `STARTER_WAIT` 75 s for the starter, then it is killed and the upgrade failed; `KEEPER_ASK_WAIT` 2 s per
  question to the keeper; `UPGRADING_WAIT` 30 s under the overlay with no word, and again for a relaunch handed to
  the window's link worker (ADR-0053), after which the window gives it up and the worker never runs it;
  `AWAIT_SERVER` 20 s for a server after a relaunch, a failed relaunch or a silent upgrade; `CarriedText::MAX_TEXT`
  1 MiB per carried text.
- New server, after an upgrade that kept the layout: `REATTACH_WAIT` 30 s (`Intervals::reattach_wait`) that a
  `Default` attach waits for the relaunched windows; at the bound a waiting attach with a launch opens a new workspace
  with it, and one without attaches as an Overview observer and is sent `OverviewRequest(Show)`.

### A cross-build contract
A new build keeps reading what an older build writes; each item changes only by addition:
- **The takeover protocol's frozen part:** `Hello { proto }`, `Welcome { proto, build }`, `Refused { proto }`,
  `Ready { kept_layout }`, `Abort { reason }` and `Released` keep their variant indices and fields, and the state
  part's version is `TAKEOVER_PROTO`; a side that does not speak the other's state part answers `Refused`. Either side
  may say `Abort`: a new server from before #671 takes the old one's as a message out of turn and fails the same way.
  Decide at the first `TAKEOVER_PROTO` bump whether a newer server also speaks the older state part, which `Hello`
  names: that would keep screens across a one-version gap. Until then any difference means the processes only.
- **The relaunch command line**, which an older server writes and a newer client parses: `--attach-workspace <id>`,
  `--overview`, `--new-workspace` with `--cwd-from <terminal>`, `--profile <name>` and `--name <name>`, or no target
  flag at all (a plain attach); every later client keeps parsing each; then `--relaunched` and,
  with text to carry, `--clipboard-fd N`; the activation token in `XDG_ACTIVATION_TOKEN` and `DESKTOP_STARTUP_ID`.
- **The carried text:** a memfd named `witty-text`, inherited across `exec`, holding format v1: one version byte (1),
  then the clipboard and the primary selection, each a little-endian `u32` length (0: none) and UTF-8 bytes, each at
  most 1 MiB, else not carried. A reader refuses any other name or version and reads nothing.
- **The keeper protocol's retired `End`:** `ToKeeper::End { server, terminal }` keeps its variant index and fields,
  and `KEEPER_PROTO` stays. No build sends it (#515) and a keeper ignores it; the slot stays because a running older
  keeper reads by index, and removing the variant would make it read the next one, `TakeOverResult`, as `End`.
- **The exit code of a server that handed itself over:** 4 (`SERVER_HANDED_OVER`,
  `crates/witty-protocol/src/keeper.rs`), which the keeper, possibly another build's, reads. 0 says the server stopped,
  and the keeper lets go of what it still owns, and, if an upgrade in progress then fails, of what that had moved from
  it; 4 says it handed over, and the keeper keeps what an upgrade that then failed gave back to it, and a server is
  started for that. A keeper from before the code takes 4 as a crash, which comes to the same. A server from before it
  exits 0 once it handed over, which reads as a stop: when an upgrade from such a server, under a newer keeper, fails
  after `Ready`, the programs it handed over are ended, whether it exits before the failure or after it. Accepted: no
  code serves older builds' servers.
- **The starter, `witty-server --take-over`**, run from a newer window: exactly one line on stdout, and exit 0 (the
  new server took over; the keeper's line, such as "The new build took over 2 terminals."), 75 (`TAKE_OVER_BUSY`,
  `EX_TEMPFAIL`: "an upgrade is already in progress"; ask again after it), 1 (it did not happen, the line says why;
  a server may still run, the old one or a plain new one, so the window connects without starting one; with no state
  folder the line is "no state folder: " and why, and nothing is started) or 2 (any other arguments: usage).

## Alternatives considered
- **A fixed handoff socket on the old server.** A second endpoint with its own peer checks and stale-file rules; the
  keeper already knows both servers.
- **Mapping old ids to new in the relaunch.** A table the old server would need from the new; keeping every id makes
  `--attach-workspace` enough.
- **Carrying the relaunch's text in environment variables.** `MAX_ARG_STRLEN` caps one at 128 KiB, and they leak into
  every child.
- **Retrying a busy upgrade by itself.** A retry needs a poll or a keeper message, and upgrades later without a fresh
  click; owner ruling on #516: the user decides when, so "Try Again" stays manual.
- **Spawning the new window, then exiting.** Two windows for a moment and a lost focus chain; `exec` keeps one
  process per window (ADR-0014).

## Consequences
- Code: the takeover protocol (`crates/witty-protocol/src/handoff.rs`) and the keeper's upgrade messages
  (`crates/witty-protocol/src/keeper.rs`); the keeper's pairing and `end_takeover`
  (`apps/keeper/src/table.rs`, `apps/keeper/src/keeper/upgrade.rs`); both servers' sides
  (`crates/witty-server/src/router/takeover.rs` and its `old`, `peer`, `new` and `incoming` modules); the starter and
  the new server's start (`apps/server/src/daemon.rs`, `apps/server/src/daemon/keeper.rs`,
  `apps/server/src/upgrade.rs`); the relaunch flags and memfd (`crates/witty-platform/src/launch.rs`,
  `crates/witty-platform/src/unix/memfd.rs`); the windows' sides (`crates/witty-ui/src/app/upgrade.rs` and its
  `old_window` and `new_window` modules, `apps/client/src/relaunch.rs`, `apps/client/src/upgrade_port.rs`); the layout
  format, `encode_layout`, `decode_layout` and `JsonLayoutCodec` (`crates/witty-persist/src/layouts.rs`); the
  `LayoutCodec` port (`crates/witty-core/src/ports.rs`) and the kept ids (`crates/witty-core/src/lifecycle/restore.rs`).
- `layouts.json` is at version 4 (an older build saves beside a newer one: ADR-0034): version 2 added each terminal's
  `id`, version 3 each workspace's and tab's, and version 4 each workspace's `shown` (a window showed it when the
  layout was saved); a version 1 or 2 file migrates with no ids, and its restore issues new ones; a file before version
  4 migrates with nothing shown. `witty-core`'s `LayoutCodec` port encodes and decodes a layout as bytes in that
  format, so an upgrade sends it without a file; `witty-persist` implements it over `encode_layout` and
  `decode_layout`. A `ServerConfig` without one refuses upgrades.
- The server tests can refuse the next takeover thread on one router (#703). The socket test
  `a_takeover_thread_that_cannot_start_resumes_before_telling_the_windows` checks the readers, queued operations,
  layout saver and a second attempt. The switch exists only with the `testing` feature.
- Tests: `the_frozen_takeover_messages_keep_their_bytes` (`crates/witty-protocol/tests/handoff.rs`);
  `step_1_restores_the_layout_with_screens_and_keeps_ids`,
  `step_2_a_rejected_layout_puts_every_terminal_in_recovered_with_screens`,
  `step_3_a_version_mismatch_restores_from_disk_with_blank_screens`,
  `step_4_terminals_unobtainable_aborts_before_ready`,
  `step_4_an_incomplete_list_of_terminals_aborts_before_ready`, `an_abort_injected_at_each_stage_tells_the_old_server`
  and `nothing_is_read_before_released` (`crates/witty-server/tests/upgrade_new.rs`);
  `an_upgrade_keeps_a_busy_shell_and_its_screen`, `an_upgrade_keeps_a_full_screen_programs_modes`,
  `an_aborted_upgrade_leaves_the_old_server_working`, `a_new_server_failing_after_ready_leaves_every_program_running`
  and `a_relaunch_names_the_workspace_the_window_showed` (`apps/server/tests/upgrade.rs`);
  `a_stop_after_released_stops_the_server_once_it_listens`,
  `a_new_server_gives_up_when_the_state_part_does_not_come_within_its_bound`,
  `a_stop_after_the_go_ahead_for_ready_closes_the_channel_at_once`,
  `step_3_without_a_layout_on_disk_recovers_every_terminal`,
  `a_default_attach_waits_for_the_relaunched_windows_then_runs`,
  `a_default_attach_waits_at_most_the_reattach_bound_then_gets_the_overview`, `a_new_workspace_attach_never_waits`,
  `without_the_layout_kept_nothing_waits` and `a_plain_start_holds_no_attach`
  (`crates/witty-server/tests/upgrade_new.rs`); `a_waiting_window_is_relaunched_when_this_server_hands_over`,
  `at_the_bound_a_waiting_launch_opens_a_new_workspace`, `a_launchs_handoff_waits_and_the_tray_does_not`,
  `launches_that_waited_are_handed_to_the_window_that_came_back` and
  `launches_that_waited_for_no_window_open_one`
  (`crates/witty-server/src/router/reattach/tests.rs`);
  `a_reattach_bound_passed_during_a_handoff_still_asks_for_the_overview`,
  `the_writer_wait_after_the_pause_looks_once_more_past_its_deadline` and
  `the_survivor_is_the_focused_window_only_if_it_is_among_them` (`crates/witty-server/src/router/takeover/tests.rs`);
  `a_waiting_launch_is_relaunched_as_that_launch`, `a_relaunch_never_writes_what_the_client_refuses` and
  `a_launch_waiting_on_a_handoff_is_relaunched_as_that_launch`
  (`crates/witty-server/src/router/takeover/old/tests.rs`);
  `a_second_takeover_is_busy` (`apps/keeper/src/keeper/tests/takeover.rs`);
  `a_failed_takeover_gives_the_terminals_back_and_retires_the_new_server` and
  `a_failed_takeover_gives_nothing_to_a_server_that_reused_the_old_pid` (`apps/keeper/src/table/tests.rs`);
  `a_takeover_past_its_bound_fails_and_the_new_server_is_killed`,
  `a_repeated_take_over_from_the_upgrades_new_server_is_ignored`,
  `an_old_server_not_connected_cancels_the_takeover_and_retires_nobody` and
  `no_channel_for_the_upgrade_cancels_it_and_retires_nobody` (`apps/keeper/src/keeper/tests/takeover.rs`);
  `the_starter_tells_each_end_of_an_upgrade_apart` (`apps/server/src/daemon/keeper/take_over.rs`);
  `the_starters_exit_says_how_the_upgrade_went` (`apps/client/src/upgrade_port.rs`);
  `relaunch_builds_the_window_command_with_token_and_clipboard_fd`,
  `the_clipboard_says_what_is_carried_before_the_window_does` and
  `handed_text_never_replaces_what_was_copied_since` (`apps/client/src/relaunch.rs`);
  the private compositor's (`crates/witty-platform/src/wayland/clipboard/tests.rs`);
  `keys_sent_before_upgrading_was_read_are_written_once_in_order_after_an_abort`,
  `a_second_handoff_after_an_abort_holds_nothing_from_the_first`,
  `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends` and
  `a_stop_during_a_handoff_starts_no_shell_and_writes_no_held_input` (`crates/witty-server/tests/upgrade/held.rs`);
  `a_stop_during_a_handoff_records_no_shell_it_never_started` (`crates/witty-server/tests/upgrade/stop.rs`);
  `an_op_waiting_at_an_upgrade_runs_after_an_abort`, `an_op_waiting_at_an_upgrade_goes_with_its_success` and
  `an_upgrade_does_not_wait_for_a_hung_window` (`crates/witty-server/tests/upgrade/ops.rs`);
  `every_end_of_a_handoff_lets_the_ops_run_and_tells_the_window`
  (`crates/witty-server/src/router/takeover/tests/abort.rs`);
  `a_stop_says_abort_before_the_channel_closes` and `a_stop_does_not_wait_on_a_full_channel`
  (`crates/witty-server/src/router/takeover/tests/abort.rs`); `an_abort_is_read_behind_a_reset`
  (`crates/witty-server/src/router/takeover/incoming.rs`);
  `an_older_server_that_says_abort_after_ready_is_not_taken_over_from`,
  `an_older_server_that_exits_after_ready_without_released_counts_as_released` and
  `an_abort_from_the_older_server_ends_the_takeover_at_each_stage_before_ready`
  (`crates/witty-server/tests/upgrade_new.rs`);
  `a_late_orphan_during_a_handoff_is_taken_over_after_an_abort`,
  `a_late_orphan_during_a_handoff_is_closed_by_a_stop` and
  `a_late_orphan_during_a_handoff_is_left_to_the_new_server`
  (`crates/witty-server/src/router/takeover/tests/late_orphans.rs`);
  `a_start_refused_during_an_upgrade_leaves_no_session` and `a_failed_start_records_no_session_and_tells_the_windows`
  (`crates/witty-server/src/router/unstarted_tests.rs`);
  `a_reopen_refused_during_an_upgrade_keeps_the_record` (`crates/witty-server/src/router/failed_start_tests.rs`);
  `a_window_that_attached_during_the_upgrade_is_relaunched_too` and
  `without_the_layout_exactly_one_connected_window_reopens_and_the_rest_close` (`crates/witty-server/tests/upgrade.rs`);
  `input_a_program_has_not_read_holds_an_upgrade_back`, `a_server_that_cannot_hand_over_is_listed_as_such`,
  `a_new_build_without_its_client_does_not_take_over`,
  `a_step_3_upgrade_keeps_every_program_and_a_window_attaching_meanwhile_starts_no_server` and
  `output_written_while_the_readers_are_paused_arrives_once` (`apps/server/tests/upgrade.rs`);
  `a_failed_copy_leaves_the_list_unended_and_the_abort_gives_the_terminals_back`
  (`apps/keeper/src/keeper/tests/takeover.rs`);
  `a_server_that_handed_over_before_its_upgrade_failed_is_restarted_for_its_programs`,
  `a_server_that_stops_after_a_failed_upgrade_lets_its_programs_go` and
  `a_new_server_exiting_after_the_old_one_stopped_brings_no_program_back`
  (`apps/keeper/src/keeper/tests/handed_over.rs`);
  `a_terminal_the_old_server_closed_mid_upgrade_is_let_go_when_it_fails` and
  `a_bound_passed_lets_go_of_what_the_old_server_closed_and_nothing_is_restarted`
  (`apps/keeper/src/keeper/tests/closes.rs`); `what_the_old_server_closed_before_it_exited_restarts_nothing` and
  `a_close_by_a_stranger_or_of_a_terminal_that_never_moved_is_ignored` (`apps/keeper/src/table/tests/closes.rs`);
  `bind_waits_for_every_holder_in_turn`, `an_answering_socket_does_not_end_the_wait`,
  `a_state_lock_held_to_the_deadline_is_an_error`, `the_holders_share_one_deadline` and
  `without_its_hook_socket_the_server_still_binds` (`apps/server/src/upgrade/tests.rs`);
  `carried_text_reads_back_and_refuses_what_it_cannot_read` (`crates/witty-ui/src/upgrade/port.rs`);
  `a_relaunch_says_whether_the_clipboard_still_held_the_copied_text`,
  `a_clipboard_set_before_the_window_opened_is_only_remembered` and
  `an_old_window_told_window_closed_under_the_overlay_exits_without_a_launch_or_a_server`
  (`crates/witty-ui/src/app/upgrade/tests.rs`);
  `restore_keeps_saved_workspace_tab_and_terminal_ids` (`crates/witty-core/src/lifecycle/restore/tests.rs`);
  `a_version_1_layout_migrates_with_no_ids` and `a_previous_version_layout_migrates_without_ids`
  (`crates/witty-persist/src/layouts/tests.rs`). The abort tests run with the `takeover-faults` feature of
  `witty-server-app`, which only its own tests enable (`WITTY_TAKEOVER_FAIL=<stage>`): `hello`, `state`,
  `terminals`, `restore` and `ready` abort before `Ready` (at `ready` the takeover thread says `Abort` in `Ready`'s
  place), and `released` fails after it, once the old server said `Released`.
- As after a crash, a terminal taken over has no shell-integration nonce, so its marks are never trusted (#426).

## Revisions
- 2026-12-17 (#695, #703). Added the old windows' visibility rule in "How the servers meet" and the takeover
  thread refusal test in "Consequences". Only the server knows where a delayed repo lookup or tray action would
  take a window. A failed thread start must also release the paused readers, operations and saver.
- 2026-12-16 (#412). Decision, "How the servers meet", added: the item on a scroll or a resize still waiting as the
  upgrade begins; and the item on what is served after an abort, replaced: "The readers resume and the saver goes on".
  Decision, "Every bound", the Old server item, added: no wait for them. Consequences, added: the tests. Why: they ran
  on the router, so none could wait as an upgrade began; they now run on the window's session, where one could change a
  terminal after its screen was sent, and to wait for them would let a window that reads nothing stop every upgrade.
- 2026-12-16 (#185). Decision, "Windows return through the layout", the item on the window that chose Upgrade…, added:
  the parenthesis on a launch's handoff. Nothing replaced. Why: two launches that waited each opened a window in single
  window mode.
- 2026-12-15 (#658). Consequences, `layouts.json`, added: "(an older build saves beside a newer one: ADR-0034)".
  Nothing replaced. Why: the version alone no longer says which file a build reads and writes.
- 2026-12-15 (#647). Decision, "How the servers meet", the item on what the old server holds, added: the exception for
  a start reopened from Recently closed or restored. Consequences, added: its test. Nothing replaced. Why: the refused
  terminal's session had been taken from Recently closed, so dropping it lost the session.
- 2026-12-15 (#674). Decision, "A server failing mid-upgrade", added: the item on the old server closing a terminal the
  new one has been given. Consequences, added: its tests. Nothing replaced. Why: the keeper ignored such a close, and a
  failed upgrade gave the terminal back to a server that never closes it again, so an ended program's entry stayed held
  (a later crash could restart a server for it), and an orphan refused after an abort ran unseen.
- 2026-12-15 (#671). Decision, "A server failing mid-upgrade", the first item's last sentence, replaced: "The old server
  closing the channel after `Ready` counts as its `Released` if its process exits within `OLD_EXIT_WAIT`." Added there
  the item on the old server stopping or aborting, and in "The fallback steps as shipped", step 4, "the old server's
  `Abort`". Consequences, added: its tests. Why: a stop of the old server between the new one's `Ready` and its
  handling looked like a crash to the new server, which took over, so a server ran on after the stop. "A cross-build
  contract", the frozen part, added: the sentence on `Abort`. Why: the old server says it too now, and an older new
  server must fail on it. "A server failing mid-upgrade", the new server's item, replaced: "then restarts the old
  server's start command once it exits; if the old server had exited first, the terminals stay with the new server,
  whose exit restarts its own command, which starts plain." And in "A cross-build contract", the item on the exit code,
  replaced: "and restarts it for that." Why: both said a server given its terminals back is itself restarted, but the
  keeper restarts nothing while the new server runs, so when the old one exits first, it is the new one's command that
  runs.
- 2026-12-15 (#604). Decision, "How the servers meet", the item on what the old server holds, added: the sentence on an
  orphan. The item after it, replaced: "once is judged by when it ended, ADR-0052), then the held commands are
  replayed", "On `Ready` the held commands and exits are dropped: the windows relaunch, and the new server closes a
  program the old one reaped, from its pidfd." and "launched command that failed at once) and drops the held commands".
  Consequences, added: its tests. Why: the old server dropped such an orphan's copies, so after an abort its program
  ran unseen, with no server reading it, for as long as the old server ran.
- 2026-12-15 (#669). Decision, "A cross-build contract", the item on the exit code of a server that handed itself over,
  replaced: "0 says the server stopped, and the keeper lets go of what it still owns;" and "the programs given back to
  it are ended." Decision, "A server failing mid-upgrade", the item on a restarted server, replaced: "Either way the
  restarted server takes the terminals as after a crash (ADR-0037's processes-only step): the programs survive, their
  screens do not, and the workspaces come from the layout saved as the upgrade began." Consequences, added: its tests.
  Why: a server that stopped during an upgrade, its exit decided before the new server's failure, left its terminals
  with the new server, whose exit then read as a crash, and a server was started for the programs just ended.
- 2026-12-15 (#660). Decision, "How the servers meet", the first item, replaced: "The keeper knows the old server by
  its start sequence, not its pid alone: a server started later with the old one's pid takes nothing from the upgrade
  and is given nothing back." Why: the keeper keyed servers, connections and owners by pid alone, so a server
  restarted with a crashed one's pid looked like the owner of its terminals and was never handed them; a server is now
  a `ServerId`, its pid and its start sequence.
- 2026-12-15 (#644). Decision, "A cross-build contract", the cost sentence of the relaunch-flags item, replaced: "comes
  back as a second window (#644); a profile". Why: the cost was stated but not decided; the owner accepted the second
  window and no relaunch flag is added.
- 2026-12-15 (#646). Decision, "A server failing mid-upgrade", "A stop after `Released`", replaced: "within binding's
  own bounds (`OLD_EXIT_WAIT`, `LOCK_WAIT`, `SOCKET_FREE_WAIT`)". "Every bound", the New server item, replaced:
  "`LOCK_WAIT` 10 s (`STORE_WAIT` + 5 s) for the server lock and `SOCKET_FREE_WAIT` 2 s for a stale socket that still
  answers." Same section, the Keeper item, replaced: "`LOCK_WAIT` 10 s, `SOCKET_FREE_WAIT` 2 s: 46 s)". Consequences,
  added: its tests. Why: a child the old server had forked but that had not reached its `exec` held copies of its locks
  and sockets, so the new server took an answering socket for a running server, or the state lock for another server's,
  and gave up an upgrade the old server had already let go of.
- 2026-12-15 (#661). Decision, "A cross-build contract", added: the item on the exit code of a server that handed itself
  over; Consequences, added: its tests. Nothing replaced. Why: such a server exited 0, as one that stopped does, and the
  keeper told them apart only by remembering which server a failed upgrade had given terminals back to.
- 2026-12-15 (#577). Decision, "How the servers meet", the held-exit item, replaced: "`Router::apply` still refuses
  any start as a guard." Same section, the stop sentence, replaced: "so it writes nothing and starts nothing on its way
  out." Why: the refused shell was dropped as an exit, so a stop during an upgrade recorded a session for a shell that
  never started; a failed spawn did the same.
- 2026-12-15 (#580). Decision, "Windows return through the layout", the waiting-window item, replaced: "It waited
  unanswered, so it is relaunched as any window is: `--attach-workspace <id>` when its attach named workspace `id`,
  else `--overview`." Same ADR, "A cross-build contract", the relaunch command line, replaced: "`--attach-workspace
  <id>` or `--overview`, then `--relaunched`". Why: a window that waited for a new workspace, a profile or a name came
  back as the Overview and lost its launch; the flags it needs are ones every later client already parses.
- 2026-12-13 (#510, #523). Decision, "Every bound", the Old server item, replaced: "and no thread is started: the turn
  that begins an upgrade blocks the router at most twice `PAUSE_WAIT`, every window already showing the overlay
  (#510);" and "`STORE_WAIT` 5 s for its save before it answers `Hello`; `RELAUNCH_FLUSH` 2 s
  (`Intervals::relaunch_flush`) for the windows to read `Relaunch`; `RELEASED_WAIT` 1 s to send `Released`." Added,
  in "Windows return through the layout", the sentence on the paste dropped after a given-up clipboard read. Why: the
  writer wait after the pause failed at once when the first wait or the pause had used its deadline up, so a reply
  written a moment later aborted the upgrade; the `Ready` turn's two accept-thread waits were missing from the list;
  and the dropped paste was a cost the clipboard item did not state.
- 2026-12-13 (#516). Decision, "Windows return through the layout", the launch request item, replaced: "later
  reconnects attach `Default`." Why: the window kept its launch request after a connection that ran it was welcomed,
  so a Restart Now… offered to a welcomed window would have run the launch a second time.
- 2026-12-13 (#520). Decision, "The fallback steps as shipped", step 4, replaced: "a bound passing, a stop, or any
  failure before `Released`." Decision, "A server failing mid-upgrade", the new server's item, replaced: "(no
  `Released` within its bound, a stop, or a listener it cannot start)". Added there the item on a stop after
  `Released`. Consequences, the abort tests' last sentence, replaced: "The abort tests run with the
  `takeover-faults` feature of `witty-server-app`, which only its own tests enable (`WITTY_TAKEOVER_FAIL=<stage>`)."
  Why: a stop after `Released` aborted, and the old server had let go of everything, so every screen was lost to a
  crash's recovery; and the fault stages had no stage after `Ready`, while `ready` failed where `restore` did.
- 2026-12-13 (#520). Decision, "A cross-build contract", the starter item's last sentence, removed: "The one
  exception: with no state folder it exits 1 and prints no line." Added, in "How the servers meet", the item on the
  shell integration scripts. Why: the new server installed its scripts as it started, before any lock, so an upgrade
  that then aborted left the new build's scripts under the old server's shells; and a starter with no state folder
  printed no line where the window reads one.
- 2026-12-13 (#520). Decision, "How the servers meet", the first item's last sentence, replaced: "One upgrade runs at
  a time: a second `TakeOver` is answered `Busy`." Added, in "A server failing mid-upgrade", the item on a new server
  hung past `TAKEOVER_BOUND`, and in "Every bound", the Keeper item. Why: a new server hung after `TakeOver` held the
  keeper's upgrade open, every later one answered `Busy`, until it exited; its own repeated `TakeOver` was answered
  `Busy`, which its starter reported as another upgrade; a server that reused the old one's pid could be given the
  terminals; and an upgrade the keeper could not begin retired the new server.
- 2026-12-13 (#516, #510). Decision, "Windows return through the layout", replaced: "**A relaunch names the workspace
  alone**: `--attach-workspace <id>` for a window that showed one, `--overview` for one that showed only the
  Overview, and `--overview` for every window when the new server did not keep the layout (`Ready.kept_layout`
  false: the old workspace ids do not hold there)." Added the two items after it. Why: without the layout, N windows
  became N identical Overview windows, and a window that attached while the upgrade ran was cut and never reopened.
- 2026-12-13 (#517). Decision, "Every bound", the Windows item, replaced: "`UPGRADING_WAIT` 30 s under the overlay
  with no word;". Why: the relaunch moved off the UI thread to the link worker, and the same bound now ends a wait
  for it.
- 2026-12-13 (#515). Decision, "Every bound", the Keeper item, removed: "Keeper: `KILL_WAIT` 2 s between an ended
  older terminal's `SIGHUP` and its `SIGKILL`." Consequences, "the keeper's pairing, `end_takeover` and `End`" lost
  `End`. Why: no server ends an older build's terminals any more, so the keeper ignores `End` and has no kill timer;
  the wire variant stays retired.
- 2026-12-13 (#510). Decision, "How the servers meet", replaced: "**Input typed or pasted that a terminal took before
  the upgrade began is never cut off; input that reaches the old server once it has begun is dropped, even if the
  upgrade aborts, and a mouse release the server writes itself during it is not held (#510).** The pause stops only
  the readers: after it, the old server waits for every terminal's writer to have written the input it holds
  (`TerminalIo::input_waiting`), and one still holding some aborts the upgrade before any window is told
  `Upgrading`, since what waits in a writer would be lost when the old server exits. No re-run is typed while an
  upgrade runs, and one still pending when the upgrade succeeds is dropped, not carried (#510)." Decision, "Every
  bound", the Old server item, replaced: "`PAUSE_WAIT` 2 s for each reader to park, all paused at once so the slowest
  bounds the wait, then `PAUSE_WAIT` again for every writer to have written its input, one bound for them all;".
  Why: a line editor blocked on its echo to a paused reader never drained its writer, so the old order aborted
  upgrades that could succeed, and the windows heard nothing while the router blocked; a pending re-run was lost on
  success.
- 2026-12-13 (#510). Decision, "How the servers meet", replaced: "**Input typed or pasted that a terminal took before
  the upgrade began is never cut off; input that reaches the old server once it has begun is dropped, even if the
  upgrade aborts (#510).**" Added the two items after it (held while it runs; served after an abort, dropped on
  success) and, in "Every bound", the Old server item's held bounds. Why: keys typed in the moment before the overlay
  appeared were lost even when the upgrade then stopped, an exit during it closed the terminal the new server was
  taking, and a stop during it placed waiting tabs and started shells on its way out.
- 2026-12-13 (#516). Consequences, `layouts.json`: "`layouts.json` is at version 3: version 2 added each terminal's
  `id` and version 3 each workspace's and tab's;" replaced by version 4, which adds each workspace's `shown`. Why: the
  new server holds a default attach until the workspaces a window showed return, and the layout (versioned, migrated)
  carries that where a new takeover message would bump `TAKEOVER_PROTO`.
- 2026-12-13 (#516). Decision, "Windows return through the layout", replaced: "The window that chose Upgrade…
  attaches the Overview, since a default attach could take a workspace a relaunched window is returning to." Why: the
  new server now holds a default attach until the relaunched windows are back, so the window re-runs its launch
  request instead.
- 2026-12-13 (#523). Decision, "Every bound", the Old server item, replaced: "and `PAUSE_WAIT` for each reader to
  park, all paused at once so the slowest bounds the wait:". Why: the pause ran one thread per terminal to bound them
  together; the port now asks every reader first and waits for each against one deadline, set from the writers' so
  that no clock is read for it.
- 2026-12-30 (#136). Decision, "How the servers meet": added the item on the messages between agents. Decision, "Every
  bound", the Old server item, replaced: "at `Ready`, 1 s each for the listener's and the hook socket's accept threads
  to end (`ACCEPT_STOP_WAIT`, `HOOK_STOP_WAIT`), then `RELAUNCH_FLUSH` 2 s (`Intervals::relaunch_flush`) for the windows
  to read `Relaunch` and `RELEASED_WAIT` 1 s to send `Released`: that turn ends well inside the new server's
  `TAKEOVER_STATE_WAIT` from `Ready` to `Released`"; added the messages' `STORE_WAIT` to the New server item and to the
  Keeper item's sum, which was 44 s. Why: a message or a user's No between the new server's start and `Released`
  would have been lost.
- 2026-12-31 (#136). Decision, the item on input during an upgrade: added the exception for clicks that keep agents from
  exchanging messages. Why: a Stop, Off or Never clicked just before the overlay came up was dropped without a word.
- 2026-12-31 (#519). Decision, "A cross-build contract", the frozen part: added what to decide at the first
  `TAKEOVER_PROTO` bump. Why: the owner put that choice off until then, and only an open issue said so.
- 2026-12-31 (#814). Decision, the item on the messages between agents: "if the file cannot be read" became "if the file
  cannot be read in time", and what becomes of a file that was not used was added. Why: one that was read too late was
  written over.
- 2026-12-31 (#816). Decision, the same item: added what happens when the control socket does not open. Why: after one
  failure no agent could list, read or send until the server restarted, and only the log said so.
- 2026-12-31 (#820). Decision, the item on a server that cannot hand over everything: "drops the channel: the new server
  aborts" became an `Abort` with the reason before that. Why: the program that asked for the upgrade printed "could not
  send Hello: Broken pipe". `Abort` is in the frozen part, and either side could always send it, so no version changed.
- 2026-12-31 (#854). Decision, "Windows return through the layout", the clipboard item, replaced: "**The clipboard text
  a window set is carried only while the clipboard still holds it**, read back within `CLIPBOARD_READ_WAIT` (300 ms,
  `TOKEN_WAIT`); no answer carries nothing." Consequences: its tests. Why: on Wayland the text was lost every time. The
  new window set it before it had the focus, which the toolkit drops without a word, and a minimized old window got no
  answer to its read.
