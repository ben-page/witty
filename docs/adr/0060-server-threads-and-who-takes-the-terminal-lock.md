# 0060. The server's threads, and who takes a terminal's lock

- Status: Accepted; revised 2026-12-31 (#798, #806)
- Date: 2026-12-16
- Deciders: owner, Claude session

## Context
A terminal's state (its screen, history and modes) is shared: one thread parses the program's output into it, and the
windows read, scroll and resize it. One lock guards it. ADR-0011 chose plain threads over an async runtime and said
which thread does what. Under it the router, the one thread that serves every window, took that lock too: to encode a
key, to scroll, to resize. A resize reflows the terminal's whole history under the lock, so one window's resize, or a
long parse, held up typing in every other window (#411, #412).

This ADR supersedes ADR-0011. It keeps its decision (no async runtime, one reader that also parses, no channel send per
read), takes the router off the lock, and lists the threads as they are.

## Decision
- **No async runtime** (tokio or other) in the server: threads and `crossbeam-channel`. The keeper, the tray helper and
  our D-Bus client do the same. Adding a runtime needs an ADR that supersedes this one.
- **The router never takes a terminal's lock.** It owns the model and the terminals' handles, and decides what each
  window may do. It encodes input from a published copy of the modes, and hands every scroll, resize and query to the
  session thread of the window that asked. So a busy terminal holds up only the windows that use it.
- **A terminal's output is read and parsed on one thread, in batches.** A batch is at most 1 MiB. Each read is parsed
  under the lock before the next read, so the program can refill the PTY meanwhile and a window can read the screen in
  between. A batch ends with one damage signal and at most one wake of the router, not one per read.

### The threads
Every thread is named; `<t>` is a terminal's id and `<n>` a connection's. A connection is one window (ADR-0014) or the
tray helper.

| Thread | What it owns | What ends it |
|---|---|---|
| **Per terminal** | | |
| `witty-start-<t>` | One attempt to start the program, including folder lookup and PTY setup | The router takes the result, or the abandoned call returns and the worker kills any late child |
| `witty-hold` | Placing the held program of one start in its systemd scope (ADR-0071) | The program is let go, 500 ms at most, or the start fails or is cancelled |
| `witty-pty-read-<t>` | Reading and parsing the output, its events, the report of the exit | The output ends, or the program has exited and its last output is read (at most 4 MiB), or a wait on the PTY fails |
| `witty-pty-write-<t>` | Every write to the PTY: input, and the terminal's own replies | Its queue closes, a write fails, or the terminal ends or is let go while a write waits |
| `witty-pty-kill-<t>` | `SIGKILL` for a program still running 2 s after its `SIGHUP` | The program ends, or the kill |
| `witty-pty-reap-<t>` | Ending a program whose terminal failed to start after it | The program is reaped |
| **Per connection** | | |
| `witty-hello-<n>` | The handshake, 2 s at most | It has started the next two, or refused |
| `witty-client-read-<n>` | Decoding and checking what the window sends: pacing goes to the session, the rest to the router | The connection ends; it tells the router |
| `witty-session-<n>` | Every write to the socket after the handshake, the pace of updates (ADR-0012), and the window's scrolls, resizes and queries | The router or the reader lets go of it, or a write fails |
| `witty-close-<n>` | Cutting the connection of a window the server closed, 2 s later, in case it does not read its last message | The cut |
| **One per server** | | |
| main | Starting everything, then waiting for the router | The router's end |
| `witty-router` | The model, the handles, every decision | The exit, or a hand-over to a newer build |
| `witty-accept` | Accepting connections | The router stops it as the server exits, before any window is closed, or hands itself over |
| `witty-persist` | Writing Recently closed, the layouts and the messages between agents | The router's last save, waited for 5 s |
| `witty-context` | Finding each terminal's git context (ADR-0028). It runs `git`, 2 s at most each | The router's end, waited for 3 s |
| `witty-ctx-probe`, `witty-ctx-reap` | Calls that may hang on a dead disk: file checks, and the reaping of a killed `git`. The context thread stops waiting for them; with 16 stuck it starts no more | The context thread lets go of it, or, once given up, the call returns; the process is reaped |
| `witty-agents` | The agent adapters' work (ADR-0019) | The server lets go of it |
| `witty-agents-hooks`, `witty-agents-hook` | The hook socket; one thread per hook line, 64 at most, 2 s each | As above; the line is read |
| `witty-agents-wake` | One command that tells an agent that a message waits for it (ADR-0022), 4 at most and one for each terminal, 10 s each | The command ends, or is killed |
| `witty-control` | Accepting the connections of agents and their tools (ADR-0022) | The server lets go of it, or an upgrade's new server is ready |
| `witty-control-retry` | Opening the control socket again after it did not open (ADR-0055) | It opens, or an upgrade or the server's end lets go of it |
| `witty-control-read`, `witty-control-write` | One each per connection, 320 at most: its requests, and the replies | The connection's end |
| `witty-config-watch` | Rereading a changed `config.toml`; the `notify` crate has a thread of its own beside it | The server's end |
| `witty-installed` | Looking up installed agents and shells at startup and on request, one scan at a time | The router drops the request channel and any active scan finishes |
| `witty-keeper-link-read`, `witty-keeper-link-write` | The socket to the keeper | The connection's end |
| `witty-signals` | `SIGINT`, `SIGTERM`, `SIGHUP` | The process's end |
| `witty-scopes` | The connection to the user's systemd, and each request for a scope (ADR-0071) | The server's end; a call it is in returns first |
| `dbus-read`, `dbus-dispatch` | That connection's incoming messages | The connection's end |
| `witty-tray-wait` | Starting the tray helper and waiting for its end | The helper's end |
| **While an upgrade runs** (ADR-0055) | | |
| `witty-takeover` | The conversation with the other build's server, on both sides | The conversation's end; the router bounds each stage |
| `witty-relaunch` | Waiting for the old server's windows to have read their last message | Their sessions' end, waited for 2 s |

Two more processes: the keeper, which holds the terminals' PTYs through a crash (ADR-0037, ADR-0050), and the tray
helper (ADR-0021, ADR-0045). Neither shares memory with the server, so neither can take a terminal's lock.

### Who takes a terminal's lock
| Thread | For what | How it waits |
|---|---|---|
| The reader | One read's parse; the end of a synchronized update that timed out | As long as it takes |
| A session | One snapshot for an update, one scroll or resize, one step of a query | In slices of 1 ms; between them it writes the router's messages and takes in what the router hands over |
| The takeover thread of the old server | Reading one screen to send | As long as it takes. The readers are paused and no scroll or resize starts; one told to run just before the pause may still hold the lock as the thread starts |

- **The modes are published as the lock is let go.** `SharedTerm` keeps a small copy of what encoding input reads, and
  writes it each time the lock is released, whoever held it and also after a panic. `SharedTerm::input_modes` reads the
  copy without the terminal's lock.
- **Lock order:** the terminal first, then the copy of the modes, or the list that says which session consumes the
  terminal's damage (`damage.rs`). Never the other way, and nothing is locked under those two.
- **A scroll or resize is an op** (`term_op.rs`). It holds the terminal's state but only a weak handle, so one that
  waits keeps no closed terminal's program alive. Each terminal has one `OpTurn`, which says which window has it, or
  had it last, and whether an upgrade holds the ops. The router marks every terminal it gives a window as that
  window's. An op asks its `OpTurn` under the terminal's lock: that is what orders two windows' sessions.
- **Each session keeps one numbered line** of its window's ops, queries and `Sync`s (`session/line.rs`).
- **What the router may still wait for:** one `ioctl` for a terminal's foreground program, and small reads in `/proc`
  (a shell's folder, name and mounts, and the name of a program new in front). For the few programs a provider answers
  for, such as `ssh`, it also reads the arguments. They are in the program's own memory, so that read can wait for the
  program, with no limit (ADR-0072). The router waits for the tray helper's `exec`. A terminal start runs on a worker
  while the router serves other windows as described below. As the server exits or hands
  itself over the router waits too, each time with a bound. One of those waits is where a busy terminal holds up every
  window: as an upgrade begins, the router waits for every writer to have written what it holds and for every reader to
  finish its batch (`wait_for_writers`, `pause_all`), at most twice `PAUSE_WAIT` (2 s) and a `WRITER_POLL` (10 ms).
  A reader whose batch waits for the lock waits for whoever holds it. Every window shows the overlay meanwhile, and the
  wait is spent also when the upgrade then aborts.

### Starting a terminal

The router keeps one start pending until it takes the worker's result or gives up. Keeper registration, the choice
of fallback shell and changes to saved sessions stay in the same turn. Another window can send input, scroll, resize,
query, receive output and updated titles, and sync. The window starting the terminal waits. A command that changes
the layout waits too, along with later commands from its sender, including `Sync`. The router replays these messages
in order before reading more. If 64 messages accumulate it abandons the start and drains the queue.

A start has 2 s across all attempts. Closing the terminal, losing its window, quitting or stopping the server can
cancel the start earlier. A timeout or cancellation ends retries. The child checks a shared cancellation descriptor
after changing folder and before `exec`. A command past that check may still run. The worker kills a late child and
lets the reader reap it. Each abandoned call still occupies one of eight worker slots until it returns. Once all
eight are occupied, new requests fail promptly.

At boot the router checks a 2 s budget between starts. The last start may take up to another 2 s. It keeps every
unattempted shell in the model and saved layout, then resumes one per turn when a worker slot is available. A new
upgrade waits for the user to retry once the remaining starts finish. A failed reopen or restore keeps its session
in Recently closed (ADR-0034). No fallback may change its folder (ADR-0030).

### The orders a user can see
"Locked" means that another thread holds the terminal's lock. Each order below holds locked or not, unless it says
otherwise.

| What is sent | What is promised | Test |
|---|---|---|
| Keys, text, pastes, focus reports, clicks | They reach the program whole, in the order the router got them, from one window or two. A paste's closing bracket comes before the next key. While an upgrade runs they are held, then written after an abort and dropped on success (ADR-0055) | `input_keeps_its_order_while_the_terminal_is_locked`, `two_windows_input_keeps_its_order_while_the_terminal_is_locked` |
| The program changes a mode, then a key | The key uses the modes of the last *finished* read. They are published before any window, event or reply can show what that read did, so a key pressed in answer to the screen never uses older ones | `modes_are_published_before_anyone_hears_of_the_output`, `a_key_after_a_frame_uses_that_frames_modes` |
| A resize, then output | The program's redraw is parsed at the new size: the state and the PTY change under one hold of the lock, since `TerminalIo::resize` takes the state its caller has locked. The first test runs on the scripted terminal, whose resize sets no PTY; the second sets a real PTY's size | `resize_changes_the_state_and_later_output_is_parsed_at_the_new_size`, `resize_reaches_pty_and_state` |
| A resize, then a key or a click | **Not promised**, on a free terminal too. The router writes the key at once; the resize runs on another thread, the session's, when it has the lock, and it reflows the history before it sets the PTY's size. With a long history a key sent right behind a resize usually reaches the program first | `typing_does_not_wait_for_the_terminal_lock` (the key does not wait) |
| Scrolls and resizes from one window | In the order sent, each at most once | `ops_run_in_the_order_sent` |
| A scroll or resize, then a query | The query runs after it. A scroll does not wait for an earlier query, so it overtakes a long search. The answer is the same text either way, since a position names text, not a row on the screen | `a_selection_after_a_scroll_reads_its_text`, `a_query_waits_for_an_op_sent_before_it`, `a_scroll_overtakes_a_running_search` |
| Any of these, then `Sync` | `Synced` comes after every op is done and every query answered that was sent before it | `synced_waits_for_ops` |
| A scroll or resize, then its terminal ends or is closed | One still waiting does nothing to it, and the close does not wait | `command_after_terminal_exit_is_harmless` |
| A scroll or resize, then the server closes its window (`WindowClosed`, `HandedOff`, a relaunch) | One still waiting when its session reaches the last message is dropped, logged at debug, and the close waits for no lock. Every `Synced` and answer still owed comes before the last message | `a_close_while_an_op_waits_ends_the_window`, `a_close_drops_the_ops_that_wait` |
| A scroll or resize, then its window detaches or its connection is cut (the usual way a window closes) | **Not promised.** The router cuts the socket and sends no last message. The session goes on until a write fails or, once the window's reader has ended, its next look at its queue; then whatever is left goes with it, unlogged. Until then an op in its line runs when it gets the lock, waiting as long as that takes, and applies, since the turn stays with the window that detached until another window takes the terminal. One still in the queue may join the line and run, or may be lost | None drives a session through a detach; `a_detached_terminals_last_resize_applies` runs the op by hand |
| Window A resizes, its tab moves to window B, B resizes | B's size stays, however late A's session is: an op whose turn comes while another window has the terminal, or had it last, is dropped | `a_late_resize_from_the_old_window_is_dropped`, `terminal_op_after_tab_moved_is_harmless` |
| A tab leaves a window and comes back before its ops ran | They still run | `a_resize_survives_a_round_trip` |
| A scroll or resize still waiting as an upgrade begins | It is held: no screen changes after it was sent. After an abort it runs, before the commands held meanwhile. On success it is gone: each new window sends its size and starts at the live screen | `an_op_waiting_at_an_upgrade_runs_after_an_abort`, `an_op_waiting_at_an_upgrade_goes_with_its_success`, `an_upgrade_does_not_wait_for_a_hung_window` |

`random_orders_keep_the_promises` runs two sessions, the router's side and an upgrade against one terminal in random
orders.

### The bounds
The owner kept these on 2026-12-13, as they are. A flooding terminal's events; over a bound the oldest go:

| Kind | Per batch, in the reader (`witty-term`, `batch.rs`) | Waiting for the router, per terminal (`pending_events.rs`) |
|---|---|---|
| Title; folder | 1 each | 1 each |
| Bells | 1; up to 16 when status reports part them | 1; up to 64 when status reports part them |
| Shell marks | 64 | 256 |
| Status reports, after a newer one has replaced those of its id | 64 | 64 |
| Notifications | 16 | 64 |
| Any kind added later | Has none yet | 256 |

A batch also keeps 16 KiB of replies to the program. A reply that does not fit is dropped whole, and so are the batch's
later ones.

The server's waits and log sizes:
- The last save waits 5 s for the disk (`STORE_WAIT`, `persist.rs`).
- A server that no client reaches exits after 30 s, if it holds no terminal (`NO_CLIENT_EXIT`, `config.rs`).
- `server.log` is rotated as a server starts when it is over 1 MiB, and within a run before it would pass 8 MiB
  (`LOG_MAX`, `LOG_RUN_MAX`, `apps/server/src/log.rs`).

None of them is a setting, by the owner's decision: each bounds a failure, and no symptom would tell a user which to
change.

Not part of that ruling: a window is dropped once more than 64 MiB or 4,096 messages wait for it (`client/queue.rs`). An op
counts until it is done and a query until it is answered. Views do not count: a newer one replaces one that waits.

## Alternatives considered
ADR-0011's stand as written there: tokio, one core loop fed per read, one `epoll` thread for every PTY, the router
writing to sockets. The others:
- **A read thread apart from the parser.** Measured slightly faster, and rejected: it is the hand-off per read that
  ADR-0011 exists to avoid. A performance fix that needs it is the owner's to decide.
- **Input on the session thread, with the scrolls and resizes.** It would keep a resize before the next key, but a key
  would wait for the lock again, and behind a window that does not read.
- **The reader alone publishes the modes.** Each other place that changes the state (a screen taken over, a later op)
  could forget to.
- **An op that holds the terminal's handle.** A stuck window would keep a closed program from its hangup.
- **A counter raised each time a terminal leaves a window, in place of who has it.** It would drop a resize the window
  believes was applied. With no check at all, a stuck window's old size could stay for good.
- **Finishing the waiting ops before an upgrade.** One more wait for the router, and one hung window would abort the
  upgrade.
- **Trying each terminal's last resize once, without waiting, as its window closes.** It would still miss a terminal
  that is locked and a connection that just ends.
- **Running only the newest of several waiting resizes.** Faster, but the program would see fewer sizes than the window
  sent.
- **`loom` for the orders between threads.** It needs its own locks in three crates, to check one read made under a
  lock. Whether an op runs is decided under the lock, so the random test's steps, whole holds of it, cover the orders
  there are.

## Consequences
- Typing in one window does not wait for another window's terminal. With a second window resizing a terminal of 10,000
  history rows without pause, the slowest of 100 echoes took 3.6 to 6.0 ms before and 0.1 to 1.0 ms after, as with no
  resize (`tests/flood_echo.rs`, three runs each).
- A window still waits for its own terminals: while its session waits for one, its updates, scrolls and answers for the
  others wait too. The router's messages go on.
- A new command that needs a terminal's state is an op or a query on the session. The router calls neither
  `SharedTerm::with` nor `try_lock_for`.
- A terminal that lives on after its window closed can keep an old size: the server's close drops the ops still
  waiting, and a detach may lose some or run them late. The next window to show it sends its own.
- A workspace view can replace one still waiting. It names each terminal it contains that was missing from any
  view it replaced (`WorkspaceView::resize_after_return`, client protocol 35). The window forgets those sizes
  just as it would if it saw the absence. The next frame showing the pane with input allowed sends its size once.
  This adds at most one id per workspace terminal and no extra queue item. A stale screen alone triggers no resize.
- A terminal costs two threads and a connection two, with about a dozen for the server.

## Revisions

- 2026-12-17 (#701) moved starts to bounded workers because a folder on an unresponsive mount could stop every
  window. The previous paragraph on router waits said
  “It starts terminals and the tray helper itself, so it waits for their `exec`, and
  first for the check of a terminal's folder: a folder on a dead disk would hold it up.”
- 2026-12-18 (#702) covered a return between views, including a second trip that drops the correction. The
  previous bound said “Bound: views replace each other while they wait, so a slow window can lose a terminal to
  another window and get it back without knowing. It then does not send its size again, and the terminal can keep
  the other window's.”
- 2026-12-20 added the discovery worker to the table. The login shell and filesystem lookups run off the router.
- 2026-12-30 (#136) added the threads that wake agents and those of the control socket to the table.
- 2026-12-31 (#798) added the threads that place a program in a systemd scope to the table (ADR-0071).
- 2026-12-31 (#816) added the thread that opens the control socket again to the table.
- 2026-12-31 (#806) added the reads that name the program in front (ADR-0072). Replaced, in Decision, in "What the
  router may still wait for":

  > one `ioctl` for a terminal's foreground program, and small reads in `/proc`
  >   (a shell's folder, name and mounts). It waits for the tray helper's `exec`.

  Why: the router asks a program's command line which host or database it is on.
